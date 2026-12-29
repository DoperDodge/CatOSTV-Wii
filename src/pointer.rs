//! Mouse / touchpad input ("allow cursor use").
//!
//! The TV is remote-first, so the pointer is an *extra*: hovering focuses
//! what is under it, a click is OK, a right click is Back and the wheel
//! moves up/down. The cursor hides itself after a few seconds without
//! movement or as soon as a key is pressed.

use eframe::egui::{self, Event, MouseWheelUnit, PointerButton, Pos2};
use std::time::{Duration, Instant};

/// Hide the cursor after this long without pointer movement.
const HIDE_AFTER: Duration = Duration::from_secs(3);
/// Wheel distance (points) that counts as one step.
const POINTS_PER_STEP: f32 = 60.0;
/// A pointer that moved less than this rests.
const RESTS: f32 = 2.0;
/// How long the pointer has to stay on a tab before its page opens. It is
/// there for less when it only passes over it.
const STAYS: Duration = Duration::from_millis(250);

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Frame {
    /// Pointer position if it moved this frame.
    pub moved_to: Option<Pos2>,
    /// Primary button released (a click) at this position.
    pub click: Option<Pos2>,
    /// Secondary (right) button released.
    pub back: bool,
    /// Wheel steps: positive = content moves down = user scrolls up.
    pub wheel: i32,
    /// A key was pressed (hides the cursor).
    pub key: bool,
}

/// What the pointer is on, to focus what it comes onto.
///
/// Only a pointer that really moves picks things: coming back from an app
/// under a resting pointer reports a move too (it would open the tab it
/// rests on).
#[derive(Debug)]
pub struct Hover<T> {
    /// Where it was when it moved last. Small steps add up from here, or a
    /// pointer that creeps onto a button would never pick it.
    from: Option<Pos2>,
    over: Option<T>,
    /// When it will have stayed on `over` for long enough (see `wait`).
    due: Option<Instant>,
}

impl<T> Default for Hover<T> {
    fn default() -> Self {
        Self {
            from: None,
            over: None,
            due: None,
        }
    }
}

impl<T: Copy + PartialEq> Hover<T> {
    /// The pointer is reported at `pos`, on `over`. Returns what it just came
    /// onto. `settled` = false: the first place it is seen at is where it
    /// happened to be.
    pub fn moved(&mut self, pos: Pos2, over: Option<T>, settled: bool) -> Option<T> {
        let moves = self
            .from
            .map_or(settled, |from| (from - pos).length() > RESTS);
        if !moves {
            self.from.get_or_insert(pos);
            return None;
        }
        self.from = Some(pos);
        if self.over == over {
            return None;
        }
        self.over = over;
        self.due = None;
        over
    }

    /// Pick what the pointer just came onto only if it stays there: a tab
    /// would open its page, and the pointer may be on its way elsewhere.
    pub fn wait(&mut self, now: Instant) {
        self.due = Some(now + STAYS);
    }

    /// When to ask `stayed` again.
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// What the pointer has stayed on since `wait`, once.
    pub fn stayed(&mut self, now: Instant) -> Option<T> {
        self.due.take_if(|due| *due <= now)?;
        self.over
    }

    /// A key or a click came first: what the pointer rests on is not picked
    /// any more.
    pub fn forget(&mut self) {
        self.due = None;
    }

    /// The pointer went away: whatever it comes onto next is new.
    pub fn left(&mut self) {
        self.over = None;
        self.due = None;
    }
}

pub struct Pointer {
    last_move: Option<Instant>,
    wheel_acc: f32,
}

impl Default for Pointer {
    fn default() -> Self {
        Self::new()
    }
}

impl Pointer {
    pub fn new() -> Self {
        Self {
            last_move: None,
            wheel_acc: 0.0,
        }
    }

    /// Read this frame's pointer events and update cursor visibility.
    pub fn collect(&mut self, ctx: &egui::Context) -> Frame {
        let mut f = Frame::default();
        ctx.input(|i| {
            for e in &i.events {
                match e {
                    Event::PointerMoved(p) => f.moved_to = Some(*p),
                    Event::PointerButton {
                        pos,
                        button,
                        pressed: false,
                        ..
                    } => match button {
                        PointerButton::Primary => f.click = Some(*pos),
                        PointerButton::Secondary => f.back = true,
                        _ => {}
                    },
                    Event::MouseWheel { unit, delta, .. } => {
                        self.wheel_acc += match unit {
                            MouseWheelUnit::Point => delta.y / POINTS_PER_STEP,
                            MouseWheelUnit::Line => delta.y,
                            MouseWheelUnit::Page => delta.y * 3.0,
                        };
                    }
                    Event::Key { pressed: true, .. } => f.key = true,
                    _ => {}
                }
            }
        });
        let steps = self.wheel_acc.trunc();
        self.wheel_acc -= steps;
        f.wheel = steps as i32;
        if f.moved_to.is_some() || f.click.is_some() {
            self.last_move = Some(Instant::now());
        }
        if f.key {
            self.last_move = None;
        }
        let visible = self.last_move.is_some_and(|t| t.elapsed() < HIDE_AFTER);
        ctx.set_cursor_icon(if visible {
            egui::CursorIcon::Default
        } else {
            egui::CursorIcon::None
        });
        if visible {
            ctx.request_repaint_after(HIDE_AFTER);
        }
        f
    }

    /// The Wii Remote's hand is the pointer now: no other cursor with it, nor
    /// after it, until a mouse moves.
    pub fn hide(&mut self, ctx: &egui::Context) {
        self.last_move = None;
        ctx.set_cursor_icon(egui::CursorIcon::None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn a_pointer_picks_what_it_comes_onto() {
        let mut h = Hover::default();
        assert_eq!(h.moved(pos2(10.0, 0.0), None, true), None);
        assert_eq!(h.moved(pos2(20.0, 0.0), Some('a'), true), Some('a'));
        assert_eq!(h.moved(pos2(30.0, 0.0), Some('a'), true), None, "only once");
        assert_eq!(h.moved(pos2(40.0, 0.0), Some('b'), true), Some('b'));
        assert_eq!(h.moved(pos2(50.0, 0.0), None, true), None);
        assert_eq!(h.moved(pos2(60.0, 0.0), Some('b'), true), Some('b'));
        // Gone and back on the same thing.
        h.left();
        assert_eq!(h.moved(pos2(63.0, 0.0), Some('b'), true), Some('b'));
    }

    #[test]
    fn a_slow_pointer_picks_as_well() {
        let mut h = Hover::default();
        h.moved(pos2(0.0, 0.0), None, true);
        // One point at a time, onto something that begins at 5.
        let picked: Vec<i16> = (1..=10)
            .filter(|&x| {
                let over = (x >= 5).then_some('a');
                h.moved(pos2(f32::from(x), 0.0), over, true).is_some()
            })
            .collect();
        assert_eq!(picked, [6]);
    }

    #[test]
    fn a_pointer_that_passes_over_a_tab_does_not_open_it() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut h = Hover::default();
        h.moved(pos2(0.0, 0.0), None, true);
        // Over one tab onto the next, and on.
        assert_eq!(h.moved(pos2(10.0, 0.0), Some('a'), true), Some('a'));
        h.wait(at(0));
        assert_eq!(h.stayed(at(120)), None);
        assert_eq!(h.moved(pos2(20.0, 0.0), Some('b'), true), Some('b'));
        h.wait(at(120));
        assert_eq!(h.stayed(at(300)), None, "neither the first nor the second");
        // A button is picked at once and doesn't wait.
        assert_eq!(h.moved(pos2(30.0, 0.0), Some('c'), true), Some('c'));
        assert_eq!(h.stayed(at(900)), None);
        assert_eq!(h.due(), None);
    }

    #[test]
    fn a_pointer_that_stays_on_a_tab_opens_it() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut h = Hover::default();
        h.moved(pos2(0.0, 0.0), None, true);
        h.moved(pos2(10.0, 0.0), Some('a'), true);
        h.wait(at(0));
        // Moving on the tab is staying, too.
        assert_eq!(h.moved(pos2(15.0, 0.0), Some('a'), true), None);
        let due = h.due().unwrap();
        assert_eq!(h.stayed(due - Duration::from_millis(1)), None);
        assert_eq!(h.stayed(due), Some('a'));
        assert_eq!(h.stayed(at(5000)), None, "only once");
        assert_eq!(h.due(), None);
    }

    #[test]
    fn a_key_or_a_click_comes_before_a_pointer_that_waits() {
        let start = Instant::now();
        let mut h = Hover::default();
        h.moved(pos2(0.0, 0.0), None, true);
        h.moved(pos2(10.0, 0.0), Some('a'), true);
        h.wait(start);
        h.forget();
        assert_eq!(h.stayed(start + Duration::from_secs(5)), None);
        // Nor is it picked again as long as it is there.
        assert_eq!(h.moved(pos2(15.0, 0.0), Some('a'), true), None);
        // The hand went away in between.
        h.moved(pos2(20.0, 0.0), Some('b'), true);
        h.wait(start);
        h.left();
        assert_eq!(h.due(), None);
        assert_eq!(h.stayed(start + Duration::from_secs(5)), None);
    }

    #[test]
    fn a_resting_pointer_picks_nothing() {
        let mut h = Hover::default();
        // Where it is when CatosTV starts.
        assert_eq!(h.moved(pos2(5.0, 5.0), Some('a'), false), None);
        assert_eq!(h.moved(pos2(6.0, 5.0), Some('a'), true), None);
        // The page under it is another one now, and it trembles.
        for x in [5.5, 6.5, 5.0, 4.0] {
            assert_eq!(h.moved(pos2(x, 5.0), Some('b'), true), None);
        }
        assert_eq!(h.moved(pos2(8.0, 5.0), Some('b'), true), Some('b'));
    }
}
