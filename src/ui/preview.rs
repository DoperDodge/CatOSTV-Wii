//! Draws pages without a screen, for tests.
//!
//! What a page puts where comes back as its click targets; and with
//! `CATOSTV_PICTURES=<folder> cargo test -p catostv --lib ui::` every scene a
//! test shows is saved there as a PNG, painted in software, so no display and
//! no graphics driver is needed. `CATOSTV_PICTURES_SCALE=2` makes them
//! 2560×1440, `CATOSTV_PICTURES_ONLY=en-help` saves the ones named like that.

use crate::canvas::Canvas;
use crate::images::Images;
use crate::theme;
use crate::ui::shell::ShellView;
use catostv_core::settings::ShellContext;
use catostv_core::shell::{Shell, Target};
use eframe::egui::{self, Color32, ColorImage, ImageData, Pos2, Rect, TextureId, vec2};
use egui::epaint::{ClippedShape, ImageDelta, Mesh, Primitive, Shape, Vertex};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

const SIZE: egui::Vec2 = vec2(1280.0, 720.0);

/// What CatosTV shows when that is how things are.
pub fn view<R>(shell: &Shell, ctx: &ShellContext, now: f64, f: impl FnOnce(&ShellView) -> R) -> R {
    view_over(false, shell, ctx, now, f)
}

/// The same with an app behind it, or not.
pub fn view_over<R>(
    over_app: bool,
    shell: &Shell,
    ctx: &ShellContext,
    now: f64,
    f: impl FnOnce(&ShellView) -> R,
) -> R {
    let (none, thumbs, cache) = (HashMap::new(), HashMap::new(), HashMap::new());
    f(&ShellView {
        shell,
        ctx,
        images: &Images::new(),
        store_icons: &none,
        toast: None,
        confirm_left: None,
        now,
        launching: None,
        launch_splash: None,
        launch_says: vec![],
        since_start: 100.0,
        page_t: 1.0,
        shots: &none,
        thumbs: &thumbs,
        fin_cache: &cache,
        fin_wanted: &RefCell::default(),
        over_app,
        blank: false,
        volume_t: 1.0,
        saver: None,
        home_bg: None,
    })
}

/// A text in the last frame, and the space its letters take.
#[derive(Debug, Clone)]
pub struct Written {
    pub text: String,
    pub rect: Rect,
}

pub struct Stage {
    ctx: egui::Context,
    now: f64,
    scale: f32,
    folder: Option<PathBuf>,
    only: String,
    shapes: Vec<ClippedShape>,
    textures: HashMap<TextureId, ColorImage>,
    texts: Vec<Written>,
}

impl Stage {
    pub fn new() -> Self {
        let ctx = egui::Context::default();
        theme::setup(&ctx);
        let set = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        Self {
            ctx,
            now: 0.0,
            scale: set("CATOSTV_PICTURES_SCALE")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1.0),
            folder: set("CATOSTV_PICTURES").map(PathBuf::from),
            only: set("CATOSTV_PICTURES_ONLY").unwrap_or_default(),
            shapes: Vec::new(),
            textures: HashMap::new(),
            texts: Vec::new(),
        }
    }

    /// Let `secs` pass in a few frames, so that animations end where they
    /// would. Returns what can be clicked in the last one.
    pub fn play<H: Copy>(
        &mut self,
        secs: f64,
        mut draw: impl FnMut(&Canvas<H>, f64),
    ) -> Vec<(Rect, H)> {
        const FRAMES: usize = 3;
        let mut hits = Vec::new();
        for i in 0..FRAMES {
            self.now += secs / FRAMES as f64;
            let mut input = egui::RawInput {
                time: Some(self.now),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
                ..Default::default()
            };
            let viewport = input.viewports.entry(input.viewport_id).or_default();
            viewport.native_pixels_per_point = Some(self.scale);
            let now = self.now;
            let mut out = self.ctx.run_ui(input, |ui| {
                let c = Canvas::new(ui, 0);
                draw(&c, now);
                hits = c.take_hits();
            });
            for (id, deltas) in std::mem::take(&mut out.textures_delta.set) {
                for delta in deltas {
                    self.update(id, delta);
                }
            }
            for id in std::mem::take(&mut out.textures_delta.free) {
                self.textures.remove(&id);
            }
            if i + 1 < FRAMES {
                continue;
            }
            self.texts.clear();
            for s in &out.shapes {
                written(&s.shape, s.clip_rect, &mut self.texts);
            }
            self.shapes = std::mem::take(&mut out.shapes);
        }
        hits
    }

    /// The space that everything in the last frame takes.
    pub fn painted(&self) -> Rect {
        (self.shapes.iter()).fold(Rect::NOTHING, |all, s| {
            all.union(s.shape.visual_bounding_rect())
        })
    }

    /// Everything there was to read in the last frame.
    pub fn texts(&self) -> &[Written] {
        &self.texts
    }

    /// What is wrong with the layout of the last frame, a dialog or page with
    /// this many buttons. `hits` is what [`Self::play`] returned: the sheet
    /// itself comes first.
    pub fn faults(&self, hits: &[(Rect, Target)], buttons: usize) -> Vec<String> {
        let mut wrong = Vec::new();
        let sheet = hits[0].0.expand(0.5);
        // Every button is there, inside, and has its own place.
        let buttons: Vec<Rect> = (0..buttons)
            .filter_map(|k| {
                let rect = hits.iter().find(|(_, t)| *t == Target::Item(k));
                if rect.is_none() {
                    wrong.push(format!("button {k} is missing"));
                }
                rect.map(|(r, _)| *r)
            })
            .collect();
        for (i, a) in buttons.iter().enumerate() {
            if !sheet.contains_rect(*a) {
                wrong.push(format!("button {i} sticks out of the sheet: {a:?}"));
            }
            for (k, b) in buttons.iter().enumerate().skip(i + 1) {
                if a.shrink(0.5).intersects(b.shrink(0.5)) {
                    wrong.push(format!("buttons {i} and {k} overlap"));
                }
            }
        }
        // Every text is inside, whole, and on its own.
        for (i, a) in self.texts.iter().enumerate() {
            if !sheet.contains_rect(a.rect) {
                wrong.push(format!("\"{}\" sticks out of the sheet", a.text));
            }
            for b in &buttons {
                let apart = !b.intersects(a.rect.shrink(1.0));
                if !(apart || b.expand(0.5).contains_rect(a.rect)) {
                    wrong.push(format!("\"{}\" runs into a button", a.text));
                }
            }
            for b in &self.texts[i + 1..] {
                if a.rect.shrink(1.0).intersects(b.rect.shrink(1.0)) {
                    wrong.push(format!("\"{}\" and \"{}\" overlap", a.text, b.text));
                }
            }
        }
        wrong
    }

    fn update(&mut self, id: TextureId, delta: ImageDelta) {
        let ImageData::Color(part) = delta.image;
        let Some([x, y]) = delta.pos else {
            self.textures.insert(id, (*part).clone());
            return;
        };
        let Some(whole) = self.textures.get_mut(&id) else {
            return;
        };
        let (w, stride) = (part.size[0], whole.size[0]);
        for (row, line) in part.pixels.chunks(w).enumerate() {
            let at = (y + row) * stride + x;
            whole.pixels[at..at + w].copy_from_slice(line);
        }
    }

    /// Save the last frame, if somebody asked for pictures.
    pub fn picture(&self, name: &str) {
        let Some(folder) = &self.folder else { return };
        if !name.contains(&self.only) {
            return;
        }
        let frame = self.ctx.tessellate(self.shapes.clone(), self.scale);
        let (w, h) = (SIZE.x * self.scale, SIZE.y * self.scale);
        let mut film = Film {
            size: [w as usize, h as usize],
            pixels: vec![[0.0; 3]; w as usize * h as usize],
        };
        for part in &frame {
            if let Primitive::Mesh(mesh) = &part.primitive
                && let Some(texture) = self.textures.get(&mesh.texture_id)
            {
                film.mesh(mesh, texture, part.clip_rect, self.scale);
            }
        }
        let bytes: Vec<u8> = film
            .pixels
            .iter()
            .flatten()
            .map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
            .collect();
        std::fs::create_dir_all(folder).unwrap();
        image::save_buffer(
            folder.join(format!("{name}.png")),
            &bytes,
            w as u32,
            h as u32,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    }
}

fn written(shape: &Shape, clip: Rect, all: &mut Vec<Written>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|s| written(s, clip, all)),
        Shape::Text(t) if !t.galley.text().trim().is_empty() => {
            let rect = t.visual_bounding_rect().intersect(clip);
            if rect.is_positive() && t.opacity_factor > 0.0 {
                all.push(Written {
                    text: t.galley.text().to_owned(),
                    rect,
                });
            }
        }
        _ => {}
    }
}

/// The picture so far, 0–1 per colour.
struct Film {
    size: [usize; 2],
    pixels: Vec<[f32; 3]>,
}

impl Film {
    fn mesh(&mut self, mesh: &Mesh, texture: &ColorImage, clip: Rect, scale: f32) {
        let clip = [
            (clip.min.x * scale).round().max(0.0) as i32,
            (clip.min.y * scale).round().max(0.0) as i32,
            ((clip.max.x * scale).round() as i32).min(self.size[0] as i32),
            ((clip.max.y * scale).round() as i32).min(self.size[1] as i32),
        ];
        for t in mesh.indices.as_chunks::<3>().0 {
            let v = t.map(|i| mesh.vertices[i as usize]);
            self.triangle(v, texture, clip, scale);
        }
    }

    fn triangle(&mut self, mut v: [Vertex; 3], texture: &ColorImage, clip: [i32; 4], scale: f32) {
        // Whole 1/256 pixels, so that neighbours share their edge exactly.
        let place = |v: &Vertex| {
            let at = |x: f32| (x * scale * 256.0).round() as i64;
            (at(v.pos.x), at(v.pos.y))
        };
        let area = |a: (i64, i64), b: (i64, i64), c: (i64, i64)| {
            (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
        };
        let mut p = [place(&v[0]), place(&v[1]), place(&v[2])];
        if area(p[0], p[1], p[2]) < 0 {
            p.swap(1, 2);
            v.swap(1, 2);
        }
        let whole = area(p[0], p[1], p[2]);
        if whole == 0 {
            return;
        }
        let ends = |of: fn(&(i64, i64)) -> i64| {
            let mut all = p.iter().map(of);
            let first = all.next().unwrap_or(0);
            all.fold((first, first), |(lo, hi), x| (lo.min(x), hi.max(x)))
        };
        let ((x0, x1), (y0, y1)) = (ends(|p| p.0), ends(|p| p.1));
        // An edge belongs to the triangle on one of its sides only.
        let edge = |a: (i64, i64), b: (i64, i64)| {
            let mine = b.1 < a.1 || (b.1 == a.1 && b.0 > a.0);
            if mine { 0 } else { -1 }
        };
        let bias = [edge(p[1], p[2]), edge(p[2], p[0]), edge(p[0], p[1])];
        let rows = ((y0 >> 8) as i32).max(clip[1])..(((y1 >> 8) + 1) as i32).min(clip[3]);
        for y in rows {
            let columns = ((x0 >> 8) as i32).max(clip[0])..(((x1 >> 8) + 1) as i32).min(clip[2]);
            for x in columns {
                let at = (i64::from(x) * 256 + 128, i64::from(y) * 256 + 128);
                let w = [
                    area(p[1], p[2], at),
                    area(p[2], p[0], at),
                    area(p[0], p[1], at),
                ];
                if (0..3).any(|i| w[i] + bias[i] < 0) {
                    continue;
                }
                let w = w.map(|w| w as f32 / whole as f32);
                let mix = |of: fn(&Vertex) -> f32| (0..3).map(|i| of(&v[i]) * w[i]).sum::<f32>();
                let light = sample(texture, mix(|v| v.uv.x), mix(|v| v.uv.y));
                let tint = [
                    mix(|v| f32::from(v.color.r())),
                    mix(|v| f32::from(v.color.g())),
                    mix(|v| f32::from(v.color.b())),
                    mix(|v| f32::from(v.color.a())),
                ];
                let part: [f32; 4] = std::array::from_fn(|i| light[i] * tint[i] / 255.0);
                let pixel = &mut self.pixels[y as usize * self.size[0] + x as usize];
                for (under, over) in pixel.iter_mut().zip(part) {
                    *under = over + *under * (1.0 - part[3]);
                }
            }
        }
    }
}

/// A texture between its pixels, 0–1.
fn sample(t: &ColorImage, u: f32, v: f32) -> [f32; 4] {
    let [w, h] = t.size;
    let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let at = |dx: i64, dy: i64| -> Color32 {
        let x = (x.floor() as i64 + dx).clamp(0, w as i64 - 1) as usize;
        let y = (y.floor() as i64 + dy).clamp(0, h as i64 - 1) as usize;
        t.pixels[y * w + x]
    };
    let corners = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)].map(|c| c.to_array().map(f32::from));
    std::array::from_fn(|i| {
        let [a, b, c, d] = corners.map(|c| c[i]);
        let (top, bottom) = (a + (b - a) * fx, c + (d - c) * fx);
        (top + (bottom - top) * fy) / 255.0
    })
}

#[test]
fn the_picture_is_what_was_drawn() {
    let mut stage = Stage::new();
    stage.folder = Some(std::env::temp_dir().join(format!("catostv-stage-{}", std::process::id())));
    let hits = stage.play(0.1, |c: &Canvas<u8>, _| {
        c.fill(
            c.r(0.0, 0.0, 1280.0, 720.0),
            0.0,
            Color32::from_rgb(10, 20, 30),
        );
        c.fill(
            c.r(100.0, 100.0, 200.0, 50.0),
            0.0,
            Color32::from_rgb(200, 100, 50),
        );
        // Half over it: blended once, also where its two triangles meet.
        c.fill(
            c.r(200.0, 0.0, 100.0, 200.0),
            0.0,
            Color32::from_black_alpha(128),
        );
        c.hit(c.r(100.0, 100.0, 200.0, 50.0), 7u8);
    });
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].1, 7);
    stage.picture("rectangles");
    let folder = stage.folder.clone().unwrap();
    let saved = image::open(folder.join("rectangles.png"))
        .unwrap()
        .to_rgb8();
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(saved.dimensions(), (1280, 720));
    let at = |x, y| saved.get_pixel(x, y).0;
    assert_eq!(at(50, 50), [10, 20, 30]);
    assert_eq!(at(150, 120), [200, 100, 50]);
    for y in 110..140 {
        for x in 210..290 {
            assert_eq!(at(x, y), [100, 50, 25], "at {x}, {y}");
        }
    }
    assert_eq!(at(310, 120), [10, 20, 30]);
}
