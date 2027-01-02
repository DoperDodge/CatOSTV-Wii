//! The performance display: a table in the corner of a display, over every
//! app and under the hands. What is in it says the shell
//! ([`crate::performance`]).

use super::Painter;
use crate::canvas::{Canvas, DESIGN_H};
use crate::raster::Painting;
use crate::theme::{self, Weight};
use catostv_core::Result;
use catostv_core::hands::Sheet;
use catostv_core::outputs::Output;
use catostv_core::overlay::{Board, Overlay, Picture, Sprite};
use eframe::egui::{Align2, Color32};

/// The shell has ended: nobody has said anything for so long (seconds).
const FORGOTTEN: f64 = 7.0;

/// Design units: the table, its rows, its letters, its distance from the
/// corner, and where its columns end that stand at the right.
const W: f32 = 436.0;
const PAD: f32 = 10.0;
const ROW: f32 = 19.0;
const LETTERS: f32 = 13.0;
const GAP: f32 = 12.0;
const ENDS: [f32; 3] = [248.0, 322.0, W - PAD];

#[derive(Default)]
pub(super) struct Corner {
    told: Option<(Sheet, f64)>,
    /// With the letters it was made for.
    painter: Option<(Painter, bool)>,
    drawn: Option<Drawn>,
}

struct Drawn {
    board: Board,
    sprite: Sprite,
    /// In logical pixels.
    size: (i32, i32),
    painting: Painting,
    rows: Vec<Vec<String>>,
}

impl Corner {
    pub fn tell(&mut self, sheet: Option<Sheet>, now: f64) {
        self.told = sheet.map(|sheet| (sheet, now));
    }

    /// The display it is on.
    pub fn display(&self) -> Option<&str> {
        self.told.as_ref().map(|(sheet, _)| sheet.display.as_str())
    }

    /// When it goes by itself.
    pub fn next(&self) -> Option<f64> {
        self.told.as_ref().map(|(_, at)| at + FORGOTTEN)
    }

    pub fn forget(&mut self, now: f64) -> bool {
        let old = self.next().is_some_and(|t| now >= t);
        if old {
            self.told = None;
        }
        old
    }

    pub fn is_on(&self, board: Board) -> bool {
        self.drawn.as_ref().is_some_and(|d| d.board == board)
    }

    pub fn lost(&mut self, board: Board) {
        self.drawn.take_if(|d| d.board == board);
    }

    pub fn hide(&mut self, overlay: &mut Overlay) -> Result<bool> {
        let Some(d) = self.drawn.take() else {
            return Ok(false);
        };
        overlay.remove_sprite(d.sprite).map(|()| true)
    }

    /// Show it on this board. Whether something changed.
    pub fn show(
        &mut self,
        overlay: &mut Overlay,
        board: Board,
        o: &Output,
        now: f64,
    ) -> Result<bool> {
        let Some((sheet, _)) = &self.told else {
            return Ok(false);
        };
        let unit = o.h as f32 / DESIGN_H;
        let size = (W * unit, height(&sheet.rows) * unit);
        let size = (size.0.ceil() as i32, size.1.ceil() as i32);
        let scale = o.scale();
        let px = |side: i32| (f64::from(side) * scale).round() as u32;
        let (w, h) = (px(size.0), px(size.1));
        let fits = |d: &Drawn| (d.board, d.size, d.painting.w) == (board, size, w);
        if self
            .drawn
            .as_ref()
            .is_some_and(|d| fits(d) && d.rows == sheet.rows)
        {
            return Ok(false);
        }
        let (rows, letters) = (sheet.rows.clone(), needs_cjk(&sheet.rows));
        if !self.drawn.as_ref().is_some_and(fits) {
            self.hide(overlay)?;
            let sprite = overlay.sprite(board, false)?;
            overlay.lowest(sprite)?;
            let gap = (GAP * unit).round() as i32;
            overlay.place(sprite, gap, gap)?;
            self.drawn = Some(Drawn {
                board,
                sprite,
                size,
                painting: Painting::new(w, h),
                rows: Vec::new(),
            });
        }
        let painter = match &mut self.painter {
            Some((painter, for_all)) if *for_all || !letters => painter,
            other => {
                let painter = Painter::default();
                theme::set_fonts(&painter.ctx, letters);
                &mut other.insert((painter, letters)).0
            }
        };
        let Some(d) = &mut self.drawn else {
            return Ok(false);
        };
        d.rows = rows;
        paint(painter, &mut d.painting, &d.rows, now);
        let picture = Picture {
            w,
            h,
            pixels: &d.painting.pixels,
            size,
            changed: (0, 0, w, h),
        };
        overlay.draw(d.sprite, &picture)?;
        Ok(true)
    }
}

fn height(rows: &[Vec<String>]) -> f32 {
    rows.len() as f32 * ROW + 2.0 * PAD - 4.0
}

fn needs_cjk(rows: &[Vec<String>]) -> bool {
    let mut letters = rows.iter().flatten().flat_map(|cell| cell.chars());
    letters.any(|c| c >= '\u{2e80}')
}

fn paint(painter: &mut Painter, on: &mut Painting, rows: &[Vec<String>], now: f64) {
    let (all, unit) = (on.all(), on.w as f32 / W);
    on.clear(all);
    painter.paint(on, all, unit, now, |c| table(c, rows));
}

fn table(c: &Canvas<()>, rows: &[Vec<String>]) {
    let back = c.r(0.0, 0.0, W, height(rows));
    c.fill(back, 8.0, Color32::from_black_alpha(190));
    let write = |x, y, at, text: &str, strong| {
        let weight = if strong {
            Weight::Semibold
        } else {
            Weight::Regular
        };
        c.text(x, y, at, text, LETTERS, Color32::WHITE, weight);
    };
    for (i, row) in rows.iter().enumerate() {
        let y = PAD - 2.0 + (i as f32 + 0.5) * ROW;
        let room = if row.len() == 1 {
            W - 2.0 * PAD
        } else {
            ENDS[0] - 76.0
        };
        if let Some(first) = row.first() {
            let text = c.fit(first, room, LETTERS, Weight::Semibold);
            write(PAD, y, Align2::LEFT_CENTER, &text, true);
        }
        for (cell, end) in row.iter().skip(1).zip(ENDS) {
            write(end, y, Align2::RIGHT_CENTER, cell, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_when_nobody_speaks_of_it() {
        let mut corner = Corner::default();
        assert_eq!((corner.display(), corner.next()), (None, None));
        let sheet = Sheet {
            display: "HDMI-A-1".into(),
            rows: vec![vec!["1920 × 1080".into()]],
        };
        corner.tell(Some(sheet.clone()), 10.0);
        assert_eq!(corner.display(), Some("HDMI-A-1"));
        assert!(!corner.forget(12.0));
        corner.tell(Some(sheet.clone()), 14.0);
        assert!(!corner.forget(20.9));
        assert!(corner.forget(21.0) && corner.display().is_none());
        corner.tell(Some(sheet), 30.0);
        corner.tell(None, 31.0);
        assert!(corner.display().is_none());
    }
}
