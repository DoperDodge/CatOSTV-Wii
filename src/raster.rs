//! Draws egui's shapes into ordinary memory, for what lies over the apps
//! (`catostv-overlay`): that program has no window, and its pictures are
//! small and change little, so it needs no graphics card.
//!
//! The result is what egui's own renderers draw: colours are multiplied and
//! blended as they are stored (in "gamma space"), pictures are read between
//! their pixels, and a pixel belongs to the triangle that covers its middle,
//! to exactly one where two triangles meet.

use eframe::egui::epaint::{ClippedPrimitive, Primitive, Vertex};
use eframe::egui::{Color32, ImageData, TextureFilter, TextureId, TexturesDelta};
use std::collections::HashMap;

/// A part of a [`Painting`]: from, to (not included), in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Area {
    pub const NOTHING: Self = Self {
        x0: i32::MAX,
        y0: i32::MAX,
        x1: i32::MIN,
        y1: i32::MIN,
    };

    pub fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    /// Left, top, width, height.
    pub fn corner_and_size(self) -> (u32, u32, u32, u32) {
        let side = |v: i32| u32::try_from(v).unwrap_or(0);
        (
            side(self.x0),
            side(self.y0),
            side(self.x1.saturating_sub(self.x0)),
            side(self.y1.saturating_sub(self.y0)),
        )
    }

    /// What both have.
    pub fn within(self, o: Self) -> Self {
        Self {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }

    /// The smallest area with both in it.
    pub fn with(self, o: Self) -> Self {
        if self.is_empty() {
            return o;
        }
        if o.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }
}

/// Blue, green, red, alpha, the colours multiplied with the alpha: what the
/// compositor takes.
#[derive(Debug, Clone, Default)]
pub struct Painting {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Painting {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            w,
            h,
            pixels: vec![[0; 4]; (w * h) as usize],
        }
    }

    pub fn all(&self) -> Area {
        Area {
            x0: 0,
            y0: 0,
            x1: self.w as i32,
            y1: self.h as i32,
        }
    }

    /// Nothing there any more.
    pub fn clear(&mut self, area: Area) {
        let a = area.within(self.all());
        if a.is_empty() {
            return;
        }
        for y in a.y0..a.y1 {
            self.row(y, a.x0, a.x1).fill([0; 4]);
        }
    }

    fn row(&mut self, y: i32, x0: i32, x1: i32) -> &mut [[u8; 4]] {
        let at = y as usize * self.w as usize;
        &mut self.pixels[at + x0 as usize..at + x1 as usize]
    }
}

struct Texture {
    w: usize,
    h: usize,
    pixels: Vec<Color32>,
    between: bool,
}

impl Texture {
    fn texel(&self, x: i32, y: i32) -> [f32; 4] {
        let x = x.clamp(0, self.w as i32 - 1) as usize;
        let y = y.clamp(0, self.h as i32 - 1) as usize;
        self.pixels[y * self.w + x].to_array().map(f32::from)
    }

    /// 0..=255 each, at a place in shares of the picture.
    fn at(&self, u: f32, v: f32) -> [f32; 4] {
        let (x, y) = (u * self.w as f32, v * self.h as f32);
        if !self.between {
            return self.texel(x.floor() as i32, y.floor() as i32);
        }
        let (x, y) = (x - 0.5, y - 0.5);
        let (left, top) = (x.floor(), y.floor());
        let (kx, ky) = (x - left, y - top);
        let (l, t) = (left as i32, top as i32);
        let (a, b) = (self.texel(l, t), self.texel(l + 1, t));
        let (c, d) = (self.texel(l, t + 1), self.texel(l + 1, t + 1));
        std::array::from_fn(|i| {
            let above = a[i] + (b[i] - a[i]) * kx;
            let below = c[i] + (d[i] - c[i]) * kx;
            above + (below - above) * ky
        })
    }
}

/// The pictures egui has handed over.
#[derive(Default)]
pub struct Raster {
    textures: HashMap<TextureId, Texture>,
}

impl Raster {
    /// What changed about the pictures; call this before [`Self::paint`].
    pub fn take(&mut self, mut delta: TexturesDelta) {
        for (id, images) in std::mem::take(&mut delta.set) {
            for image in images {
                let ImageData::Color(new) = &image.image;
                let [w, h] = new.size;
                match (image.pos, self.textures.get_mut(&id)) {
                    (Some([x, y]), Some(t)) if x + w <= t.w && y + h <= t.h => {
                        for (i, row) in new.pixels.chunks_exact(w.max(1)).enumerate() {
                            let at = (y + i) * t.w + x;
                            t.pixels[at..at + w].copy_from_slice(row);
                        }
                    }
                    (Some(_), _) => {}
                    (None, _) => {
                        let t = Texture {
                            w,
                            h,
                            pixels: new.pixels.clone(),
                            between: image.options.magnification == TextureFilter::Linear,
                        };
                        self.textures.insert(id, t);
                    }
                }
            }
        }
        for id in std::mem::take(&mut delta.free) {
            self.textures.remove(&id);
        }
    }

    /// Paint over what is there, inside `area`. Returns where something was
    /// painted.
    pub fn paint(
        &self,
        on: &mut Painting,
        area: Area,
        shapes: &[ClippedPrimitive],
        pixels_per_point: f32,
    ) -> Area {
        let area = area.within(on.all());
        let mut touched = Area::NOTHING;
        for shape in shapes {
            let Primitive::Mesh(mesh) = &shape.primitive else {
                continue;
            };
            let Some(texture) = self.textures.get(&mesh.texture_id) else {
                continue;
            };
            let px = |v: f32| (v * pixels_per_point).round() as i32;
            let clip = Area {
                x0: px(shape.clip_rect.min.x),
                y0: px(shape.clip_rect.min.y),
                x1: px(shape.clip_rect.max.x),
                y1: px(shape.clip_rect.max.y),
            }
            .within(area);
            if clip.is_empty() {
                continue;
            }
            for t in mesh.indices.as_chunks::<3>().0 {
                let corner = |i: usize| mesh.vertices.get(t[i] as usize);
                if let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) {
                    let t = triangle(on, clip, texture, [a, b, c], pixels_per_point);
                    touched = touched.with(t);
                }
            }
        }
        touched
    }
}

/// Parts of a pixel the corners are rounded to: with whole numbers two
/// triangles agree about the edge they share.
const PARTS: i64 = 256;

/// Everything about a corner that runs evenly across a triangle.
type Values = [f32; 6];

fn values(v: &Vertex) -> Values {
    let c = v.color.to_array().map(f32::from);
    [c[0], c[1], c[2], c[3], v.uv.x, v.uv.y]
}

fn triangle(
    on: &mut Painting,
    clip: Area,
    texture: &Texture,
    corners: [&Vertex; 3],
    scale: f32,
) -> Area {
    let fixed = |v: f32| (f64::from(v * scale) * PARTS as f64).round() as i64;
    let mut p = corners.map(|v| (fixed(v.pos.x), fixed(v.pos.y)));
    let mut v = corners.map(values);
    let across = |a: (i64, i64), b: (i64, i64), c: (i64, i64)| {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    };
    let mut size = across(p[0], p[1], p[2]);
    if size == 0 {
        return Area::NOTHING;
    }
    if size < 0 {
        p.swap(1, 2);
        v.swap(1, 2);
        size = -size;
    }
    // The pixels whose middle can be inside.
    let low = |a: i64, b: i64, c: i64| (a.min(b).min(c) - PARTS / 2).div_euclid(PARTS) as i32;
    let high = |a: i64, b: i64, c: i64| (a.max(b).max(c) + PARTS / 2).div_euclid(PARTS) as i32 + 1;
    let bounds = Area {
        x0: low(p[0].0, p[1].0, p[2].0),
        y0: low(p[0].1, p[1].1, p[2].1),
        x1: high(p[0].0, p[1].0, p[2].0),
        y1: high(p[0].1, p[1].1, p[2].1),
    }
    .within(clip);
    if bounds.is_empty() {
        return Area::NOTHING;
    }
    // The edge opposite to each corner: its value at the middle of the first
    // pixel, and how that changes to the right and down. Inside all three
    // are positive; on the edge itself only for the left and the top one.
    let edge = |a: (i64, i64), b: (i64, i64)| {
        let middle = (
            i64::from(bounds.x0) * PARTS + PARTS / 2,
            i64::from(bounds.y0) * PARTS + PARTS / 2,
        );
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let ours = dy < 0 || (dy == 0 && dx > 0);
        (
            across(a, b, middle),
            -dy * PARTS,
            dx * PARTS,
            i64::from(!ours),
        )
    };
    let edges = [edge(p[1], p[2]), edge(p[2], p[0]), edge(p[0], p[1])];
    // The same for what runs across it.
    let share = 1.0 / size as f64;
    let run = |f: fn(&(i64, i64, i64, i64)) -> i64| -> [f64; 6] {
        std::array::from_fn(|i| {
            (0..3)
                .map(|c| f(&edges[c]) as f64 * share * f64::from(v[c][i]))
                .sum()
        })
    };
    let (start, right, down) = (run(|e| e.0), run(|e| e.1), run(|e| e.2));
    let same = |i: usize| v[0][i] == v[1][i] && v[1][i] == v[2][i];
    let one_texel = same(4) && same(5);
    let one_colour = (0..4).all(same);

    let mut touched = Area::NOTHING;
    for y in bounds.y0..bounds.y1 {
        let rows = i64::from(y - bounds.y0);
        let (mut from, mut to) = (0i64, i64::from(bounds.x1 - bounds.x0));
        for (at, step, next, not) in edges {
            // at + step * x >= 1 for an edge that is not ours, else >= 0.
            let here = at + next * rows - not;
            match step {
                0 if here < 0 => to = from,
                0 => {}
                1.. => from = from.max((-here).div_euclid(step) + i64::from((-here) % step != 0)),
                _ => to = to.min(here.div_euclid(-step) + 1),
            }
        }
        if from >= to {
            continue;
        }
        let (x0, x1) = (bounds.x0 + from as i32, bounds.x0 + to as i32);
        touched = touched.with(Area {
            x0,
            y0: y,
            x1,
            y1: y + 1,
        });
        let here: [f32; 6] = std::array::from_fn(|i| {
            (start[i] + down[i] * rows as f64 + right[i] * from as f64) as f32
        });
        let step = right.map(|v| v as f32);
        let row = on.row(y, x0, x1);
        if one_texel {
            let t = texture.at(v[0][4], v[0][5]).map(|c| c / 255.0);
            if one_colour {
                let c = std::array::from_fn(|i| v[0][i] * t[i]);
                fill(row, whole(c));
                continue;
            }
            for (i, pixel) in row.iter_mut().enumerate() {
                let c = std::array::from_fn(|j| (here[j] + step[j] * i as f32) * t[j]);
                over(pixel, whole(c));
            }
        } else {
            for (i, pixel) in row.iter_mut().enumerate() {
                let at = |j: usize| here[j] + step[j] * i as f32;
                let t = texture.at(at(4), at(5));
                if t[3] == 0.0 && t[0] == 0.0 && t[1] == 0.0 && t[2] == 0.0 {
                    continue;
                }
                let c = if one_colour {
                    std::array::from_fn(|j| v[0][j] * t[j] / 255.0)
                } else {
                    std::array::from_fn(|j| at(j) * t[j] / 255.0)
                };
                over(pixel, whole(c));
            }
        }
    }
    touched
}

/// Red, green, blue, alpha → a pixel.
fn whole(c: [f32; 4]) -> [u8; 4] {
    let r = |v: f32| (v + 0.5) as u8;
    [r(c[2]), r(c[1]), r(c[0]), r(c[3])]
}

fn fill(row: &mut [[u8; 4]], c: [u8; 4]) {
    match c {
        [_, _, _, 255] => row.fill(c),
        [0, 0, 0, 0] => {}
        _ => {
            for p in row {
                over(p, c);
            }
        }
    }
}

/// Put a colour over what is there.
fn over(p: &mut [u8; 4], c: [u8; 4]) {
    let rest = 255 - u32::from(c[3]);
    for (p, c) in p.iter_mut().zip(c) {
        // Divided by 255 and rounded.
        let v = u32::from(*p) * rest + 127;
        *p = (u32::from(c) + ((v + 1 + (v >> 8)) >> 8)).min(255) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{
        self, ColorImage, Mesh, Pos2, Rect, Stroke, TextureOptions, epaint::ImageDelta, pos2, vec2,
    };

    const WHITE: TextureId = TextureId::Managed(0);

    fn raster(id: TextureId, size: [usize; 2], pixels: &[Color32]) -> Raster {
        let mut r = Raster::default();
        r.take(delta(id, None, size, pixels));
        r
    }

    fn delta(
        id: TextureId,
        pos: Option<[usize; 2]>,
        size: [usize; 2],
        pixels: &[Color32],
    ) -> TexturesDelta {
        let image = ColorImage::new(size, pixels.to_vec());
        let mut d = TexturesDelta::default();
        d.push(
            id,
            match pos {
                Some(p) => ImageDelta::partial(p, image, TextureOptions::LINEAR),
                None => ImageDelta::full(image, TextureOptions::LINEAR),
            },
        );
        d
    }

    fn mesh(corners: &[(f32, f32)], color: Color32) -> ClippedPrimitive {
        let mut m = Mesh::default();
        for &(x, y) in corners {
            m.vertices.push(Vertex {
                pos: pos2(x, y),
                uv: Pos2::ZERO,
                color,
            });
        }
        for i in 2..corners.len() as u32 {
            m.add_triangle(0, i - 1, i);
        }
        ClippedPrimitive {
            clip_rect: Rect::EVERYTHING,
            primitive: Primitive::Mesh(m),
        }
    }

    #[test]
    fn shapes_cover_each_pixel_once() {
        let r = raster(WHITE, [1, 1], &[Color32::WHITE]);
        let half = Color32::from_rgba_premultiplied(100, 50, 0, 128);
        // Fans with edges in every direction, in both ways round.
        let shapes: [&[(f32, f32)]; 4] = [
            &[(2.0, 3.0), (13.0, 3.0), (13.0, 9.0), (2.0, 9.0)],
            &[(2.0, 9.0), (13.0, 9.0), (13.0, 3.0), (2.0, 3.0)],
            &[
                (8.0, 1.0),
                (14.3, 6.1),
                (11.7, 13.9),
                (4.2, 14.4),
                (1.1, 5.6),
            ],
            &[(0.5, 0.5), (15.5, 2.5), (9.5, 15.5)],
        ];
        for shape in shapes {
            let mut p = Painting::new(16, 16);
            let all = p.all();
            let touched = r.paint(&mut p, all, &[mesh(shape, half)], 1.0);
            let mut area = 0.0;
            for (i, a) in shape.iter().enumerate() {
                let b = shape[(i + 1) % shape.len()];
                area += f64::from(a.0 * b.1 - b.0 * a.1) / 2.0;
            }
            let painted = p.pixels.iter().filter(|c| c[3] > 0).count();
            assert!(
                p.pixels
                    .iter()
                    .all(|c| *c == [0; 4] || *c == [0, 50, 100, 128]),
                "a pixel was painted twice"
            );
            assert!(
                (painted as f64 - area.abs()).abs() <= 6.0,
                "{painted} {area}"
            );
            assert!(!touched.is_empty() && touched.within(p.all()) == touched);
        }
        // A rectangle on whole pixels is exact.
        let mut p = Painting::new(16, 16);
        let all = p.all();
        let touched = r.paint(&mut p, all, &[mesh(shapes[0], half)], 1.0);
        assert_eq!(p.pixels.iter().filter(|c| c[3] > 0).count(), 66);
        assert_eq!(
            touched,
            Area {
                x0: 2,
                y0: 3,
                x1: 13,
                y1: 9
            }
        );
        // Twice as large on a 4K TV.
        let mut p = Painting::new(32, 32);
        let all = p.all();
        r.paint(&mut p, all, &[mesh(shapes[0], half)], 2.0);
        assert_eq!(p.pixels.iter().filter(|c| c[3] > 0).count(), 264);
    }

    #[test]
    fn colours_lie_over_each_other() {
        let r = raster(WHITE, [1, 1], &[Color32::WHITE]);
        let all = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let mut p = Painting::new(4, 4);
        let whole = p.all();
        let red = Color32::from_rgb(200, 0, 0);
        let veil = Color32::from_rgba_premultiplied(0, 0, 60, 51);
        r.paint(&mut p, whole, &[mesh(&all, red), mesh(&all, veil)], 1.0);
        assert!(p.pixels.iter().all(|c| *c == [60, 0, 160, 255]));
        // Only where it may.
        let part = Area {
            x0: 1,
            y0: 1,
            x1: 3,
            y1: 2,
        };
        p.clear(part);
        assert_eq!(p.pixels.iter().filter(|c| c[3] == 0).count(), 2);
        r.paint(&mut p, part, &[mesh(&all, red)], 1.0);
        assert_eq!(
            p.pixels.iter().filter(|c| **c == [0, 0, 200, 255]).count(),
            2
        );
    }

    #[test]
    fn pictures_keep_their_pixels_and_run_between_them() {
        let (a, b) = (
            Color32::from_rgb(10, 20, 30),
            Color32::from_rgb(110, 120, 130),
        );
        let id = TextureId::Managed(7);
        let mut r = raster(id, [2, 1], &[a, a]);
        r.take(delta(id, Some([1, 0]), [1, 1], &[b]));
        let quad = |w: f32| {
            let mut m = Mesh::with_texture(id);
            m.add_rect_with_uv(
                Rect::from_min_size(Pos2::ZERO, vec2(w, 1.0)),
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            ClippedPrimitive {
                clip_rect: Rect::EVERYTHING,
                primitive: Primitive::Mesh(m),
            }
        };
        let paint = |r: &Raster, w: u32| {
            let mut p = Painting::new(w, 1);
            let all = p.all();
            r.paint(&mut p, all, &[quad(w as f32)], 1.0);
            p.pixels
        };
        assert_eq!(paint(&r, 2), [[30, 20, 10, 255], [130, 120, 110, 255]]);
        let wide = paint(&r, 4);
        assert_eq!(wide[0], [30, 20, 10, 255]);
        assert_eq!(wide[1], [55, 45, 35, 255], "a quarter of the way");
        assert_eq!(wide[3], [130, 120, 110, 255]);
        let mut gone = TexturesDelta::default();
        gone.free.insert(id);
        r.take(gone);
        assert_eq!(paint(&r, 2), [[0; 4]; 2], "nothing to paint with");
    }

    /// Against what egui means: a soft round shape and a word.
    #[test]
    fn egui_draws_through_it() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(80.0, 40.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let p = ui.painter();
            p.circle(
                pos2(20.0, 20.0),
                10.0,
                Color32::from_rgb(0, 200, 0),
                Stroke::NONE,
            );
            p.text(
                pos2(40.0, 20.0),
                egui::Align2::LEFT_CENTER,
                "TV",
                egui::FontId::proportional(20.0),
                Color32::WHITE,
            );
        });
        let mut r = Raster::default();
        r.take(std::mem::take(&mut out.textures_delta));
        let shapes = ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut p = Painting::new(80, 40);
        let all = p.all();
        r.paint(&mut p, all, &shapes, 1.0);
        let at = |x: usize, y: usize| p.pixels[y * 80 + x];
        assert_eq!(at(20, 20), [0, 200, 0, 255]);
        assert_eq!(at(5, 5), [0; 4]);
        let disc: f64 = (0..40)
            .flat_map(|y| (0..36).map(move |x| (x, y)))
            .map(|(x, y)| f64::from(at(x, y)[3]) / 255.0)
            .sum();
        assert!((disc - 314.2).abs() < 4.0, "{disc}");
        let word = (36..80)
            .flat_map(|x| (0..40).map(move |y| (x, y)))
            .filter(|&(x, y)| at(x, y)[3] > 200)
            .count();
        assert!(word > 40, "{word} bright pixels");
    }
}
