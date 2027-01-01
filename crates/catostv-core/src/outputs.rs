//! The displays as the compositor lays them out, followed on a Wayland
//! connection: for the Wii Remote's pointer ([`crate::wlpointer`]), its
//! finger ([`crate::touch`]) and what lies over the apps
//! ([`crate::overlay`]).

use crate::error::Result;
use crate::wayland::{Arg, Conn, rd_str, rd_u32};

const MANAGER: &str = "zxdg_output_manager_v1";

/// A display, where it is in the layout (logical pixels).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Output {
    /// `HDMI-A-1`
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// The longer side in the display's own pixels; 0: not known.
    pub pixels: i32,
}

impl Output {
    /// The display's own pixels for each logical one (`display.rs` sets
    /// that: 2 on a 4K TV).
    pub fn scale(&self) -> f64 {
        let long = self.w.max(self.h);
        if self.pixels > 0 && long > 0 {
            f64::from(self.pixels) / f64::from(long)
        } else {
            1.0
        }
    }
}

/// The displays as the compositor lays them out.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Layout {
    pub outputs: Vec<Output>,
}

impl Layout {
    /// The display to point at: the named one, else the first.
    pub fn choose(&self, name: &str) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|o| !name.is_empty() && o.name == name)
            .or(self.outputs.first())
    }

    /// Width divided by height of that display.
    pub fn aspect(&self, name: &str) -> Option<f64> {
        self.choose(name)
            .map(|o| f64::from(o.w) / f64::from(o.h.max(1)))
    }

    /// A place on the display (0..=1) as a share of the whole layout. The
    /// far edges are the last pixel, not the next display.
    pub fn place(&self, name: &str, x: f64, y: f64) -> Option<(f64, f64)> {
        let on = self.choose(name)?;
        let left = self.outputs.iter().map(|o| o.x).min()?;
        let top = self.outputs.iter().map(|o| o.y).min()?;
        let right = self.outputs.iter().map(|o| o.x + o.w).max()?;
        let bottom = self.outputs.iter().map(|o| o.y + o.h).max()?;
        let share = |at: f64, from: i32, size: i32, low: i32, high: i32| {
            let px = f64::from(from - low) + at.clamp(0.0, 1.0) * f64::from((size - 1).max(0));
            px / f64::from((high - low).max(1))
        };
        Some((
            share(x, on.x, on.w, left, right),
            share(y, on.y, on.h, top, bottom),
        ))
    }
}

/// A `wl_output` and what is known about it.
struct Known {
    /// Its number in the registry.
    global: u32,
    object: u32,
    /// Its `zxdg_output_v1`.
    xdg: u32,
    output: Output,
}

/// Follows the displays. Every message of the connection that could be about
/// them goes to [`Self::event`].
#[derive(Default)]
pub(crate) struct Outputs {
    manager: Option<u32>,
    known: Vec<Known>,
    /// Announced, not asked about yet: (number, version).
    new: Vec<(u32, u32)>,
    layout: Layout,
}

impl Outputs {
    /// A global of the registry; true when it is one of these.
    pub(crate) fn global(
        &mut self,
        conn: &mut Conn,
        (global, interface, version): (u32, &str, u32),
    ) -> Result<bool> {
        match interface {
            MANAGER => self.manager = Some(conn.bind(global, MANAGER, version.min(3))?),
            "wl_output" => self.new.push((global, version)),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// A global is gone.
    pub(crate) fn gone(&mut self, global: u32) {
        self.known.retain(|k| k.global != global);
        self.new.retain(|n| n.0 != global);
    }

    /// Ask about the displays that are new, and take stock.
    pub(crate) fn settle(&mut self, conn: &mut Conn) -> Result<()> {
        if let Some(manager) = self.manager {
            for (global, version) in std::mem::take(&mut self.new) {
                let object = conn.bind(global, "wl_output", version.min(2))?;
                let xdg = conn.new_id();
                // get_xdg_output(id, output)
                conn.send(manager, 1, &[Arg::U(xdg), Arg::U(object)])?;
                self.known.push(Known {
                    global,
                    object,
                    xdg,
                    output: Output::default(),
                });
            }
        }
        self.layout.outputs = self
            .known
            .iter()
            .map(|k| k.output.clone())
            .filter(|o| o.w > 0 && o.h > 0)
            .collect();
        if self.layout.outputs.is_empty() {
            // Between two displays, or a compositor that does not say: the
            // whole layout is the display.
            self.layout.outputs.push(Output {
                name: String::new(),
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
                pixels: 0,
            });
        }
        Ok(())
    }

    pub(crate) fn event(&mut self, obj: u32, op: u16, args: &[u8]) {
        let int = |at| rd_u32(args, at).unwrap_or(0) as i32;
        for k in &mut self.known {
            if k.xdg == obj {
                match op {
                    0 => (k.output.x, k.output.y) = (int(0), int(4)),
                    1 => (k.output.w, k.output.h) = (int(0), int(4)),
                    3 => k.output.name = rd_str(args, &mut 0).unwrap_or_default(),
                    _ => {}
                }
            } else if k.object == obj && op == 1 && int(0) & 1 != 0 {
                // wl_output.mode: the current one.
                k.output.pixels = int(4).max(int(8));
            }
        }
    }

    pub(crate) fn layout(&self) -> &Layout {
        &self.layout
    }

    /// The `wl_output` of the display with this name.
    pub(crate) fn object(&self, name: &str) -> Option<u32> {
        self.known
            .iter()
            .find(|k| k.output.name == name)
            .map(|k| k.object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_on_one_display_is_a_place_in_the_layout() {
        let out = |name: &str, x, w, h| Output {
            name: name.into(),
            x,
            w,
            h,
            ..Output::default()
        };
        let both = Layout {
            outputs: vec![out("A", -1280, 1280, 720), out("B", 0, 1920, 1080)],
        };
        let px = |name, x, y| {
            let (x, y) = both.place(name, x, y).unwrap();
            ((x * 3200.0).round(), (y * 1080.0).round())
        };
        assert_eq!(px("A", 0.0, 0.0), (0.0, 0.0));
        assert_eq!(px("A", 1.0, 1.0), (1279.0, 719.0));
        assert_eq!(px("B", 0.0, 0.5), (1280.0, 540.0));
        assert_eq!(px("B", 2.0, -1.0), (3199.0, 0.0), "never outside");
        assert_eq!(px("gone", 1.0, 0.0), (1279.0, 0.0));
        assert_eq!(Layout::default().place("", 0.5, 0.5), None);
    }

    #[test]
    fn a_4k_display_has_two_pixels_for_each() {
        let mut o = Output {
            w: 1920,
            h: 1080,
            ..Output::default()
        };
        assert_eq!(o.scale(), 1.0, "not known");
        o.pixels = 3840;
        assert_eq!(o.scale(), 2.0);
        // Upright: the mode is still the wide one.
        (o.w, o.h) = (1080, 1920);
        assert_eq!(o.scale(), 2.0);
    }
}
