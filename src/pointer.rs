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
/// Whatever started the screensaver has been put down when the pointer has
/// rested this long.
const PUT_DOWN: Duration = Duration::from_secs(10);
/// How long the pointer has to stay on a tab before its page opens. It is
/// there for less when it only passes over it.
const STAYS: Duration = Duration::from_millis(250);

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Frame {
    /// Pointer position if it was reported this frame.
    pub moved_to: Option<Pos2>,
    /// It is somewhere else than before. (The compositor reports a resting
    /// pointer too, when it comes back from an app or its picture changes.)
    pub moves: bool,
    /// It came onto this window: whatever moved it before was elsewhere.
    pub comes: bool,
    /// Something was done with a mouse or a keyboard, however little and
    /// whether or not it means anything here: it lights a display that is off.
    pub stirs: bool,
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

/// The mouse or the Wii Remote that started the screensaver: it is still in
/// somebody's hand, and what it does until it is put down is no wish to have
/// the TV back.
#[derive(Debug, Default)]
pub struct PutDown {
    /// It moved last, and has not rested since.
    moved: Option<Instant>,
}

impl PutDown {
    /// The screensaver was started by hand.
    pub fn begin(&mut self, now: Instant) {
        self.moved = Some(now);
    }

    /// The pointer moves: has it rested before, so that somebody is back?
    pub fn is_back(&mut self, now: Instant) -> bool {
        let rested = self
            .moved
            .is_none_or(|t| now.saturating_duration_since(t) >= PUT_DOWN);
        self.moved = (!rested).then_some(now);
        rested
    }
}

/// Whether a mouse has moved the pointer from where the Wii Remote's hand left
/// it. An app that opens would show it there, so the remote's service puts it
/// away then; that must not happen to somebody's mouse.
#[derive(Debug, Default)]
pub struct Mouse {
    has_it: bool,
}

impl Mouse {
    /// `true` once a mouse has moved it, until the hand (`hand`) or an app has
    /// had it again.
    pub fn takes(&mut self, f: &Frame, hand: bool) -> bool {
        if hand || f.comes {
            self.has_it = false;
            return false;
        }
        f.moves && !std::mem::replace(&mut self.has_it, true)
    }
}

pub struct Pointer {
    /// Where it was when it moved last, and where it was reported last.
    at: Option<Pos2>,
    seen: Option<Pos2>,
    /// It is on this window.
    here: bool,
    last_move: Option<Instant>,
    wheel_acc: f32,
    /// The buttons that are down.
    down: Vec<PointerButton>,
}

impl Default for Pointer {
    fn default() -> Self {
        Self::new()
    }
}

impl Pointer {
    pub fn new() -> Self {
        Self {
            at: None,
            seen: None,
            here: false,
            last_move: None,
            wheel_acc: 0.0,
            down: Vec::new(),
        }
    }

    /// Whatever is held now counts for nothing when it is let go of.
    pub fn let_go(&mut self) {
        self.down.clear();
    }

    /// Read this frame's pointer events and update cursor visibility.
    pub fn collect(&mut self, ctx: &egui::Context) -> Frame {
        let mut f = Frame::default();
        ctx.input(|i| {
            for e in &i.events {
                f.stirs |= match e {
                    Event::PointerMoved(p) => self.seen.replace(*p) != Some(*p),
                    Event::PointerButton { .. } | Event::MouseWheel { .. } | Event::Key { .. } => {
                        true
                    }
                    _ => false,
                };
                match e {
                    Event::PointerMoved(p) => {
                        f.moved_to = Some(*p);
                        f.comes |= !std::mem::replace(&mut self.here, true);
                    }
                    Event::PointerGone => self.here = false,
                    Event::PointerButton {
                        button,
                        pressed: true,
                        ..
                    } => self.down.push(*button),
                    Event::PointerButton { pos, button, .. } => {
                        let held = self.down.len();
                        self.down.retain(|b| b != button);
                        match button {
                            _ if self.down.len() == held => {}
                            PointerButton::Primary => f.click = Some(*pos),
                            PointerButton::Secondary => f.back = true,
                            _ => {}
                        }
                    }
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
        if let Some(pos) = f.moved_to
            && self.at.is_none_or(|at| (at - pos).length() > RESTS)
        {
            self.at = Some(pos);
            f.moves = true;
        }
        if f.moves || f.click.is_some() {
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

    /// A frame with these places of the pointer; and whether it shows then.
    fn frame(p: &mut Pointer, ctx: &egui::Context, places: &[f32]) -> (Frame, bool) {
        let at = |&x| Event::PointerMoved(pos2(x, 300.0));
        with(p, ctx, places.iter().map(at).collect())
    }

    fn with(p: &mut Pointer, ctx: &egui::Context, events: Vec<Event>) -> (Frame, bool) {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut f = Frame::default();
        let mut out = ctx.run_ui(input, |ui| f = p.collect(ui.ctx()));
        out.textures_delta.clear();
        (f, out.platform_output.cursor_icon != egui::CursorIcon::None)
    }

    #[test]
    fn a_pointer_that_is_only_reported_again_has_not_moved() {
        let ctx = egui::Context::default();
        let mut p = Pointer::new();
        let (f, shows) = frame(&mut p, &ctx, &[480.0, 500.0]);
        assert!(f.moves && shows);
        // The Wii Remote was switched off. Later the compositor changes its
        // cursors, and says once more where the pointer is.
        p.hide(&ctx);
        let (f, shows) = frame(&mut p, &ctx, &[500.0]);
        assert_eq!(f.moved_to, Some(pos2(500.0, 300.0)));
        assert!(!f.moves && !shows);
        // Nor does a mouse that trembles, but a slow one does.
        for x in [501.0, 499.0, 501.5] {
            assert!(!frame(&mut p, &ctx, &[x]).0.moves, "{x}");
        }
        assert!(!frame(&mut p, &ctx, &[]).0.moves);
        let (f, shows) = frame(&mut p, &ctx, &[502.5]);
        assert!(f.moves && shows);
    }

    #[test]
    fn a_mouse_takes_the_pointer_from_the_hand() {
        let ctx = egui::Context::default();
        let (mut p, mut m) = (Pointer::new(), Mouse::default());
        let mut takes = |places: &[f32], hand| {
            let f = frame(&mut p, &ctx, places).0;
            m.takes(&f, hand)
        };
        // Where it is when CatosTV starts says nothing.
        assert!(!takes(&[300.0], false));
        // The hand moves it, and goes. It is reported once more.
        assert!(!takes(&[400.0], true));
        assert!(!takes(&[500.0], true));
        assert!(!takes(&[500.0], false));
        assert!(!takes(&[501.0], false), "the table shakes");
        assert!(takes(&[504.0], false));
        assert!(!takes(&[600.0], false), "once is enough");
        assert!(!takes(&[700.0], true));
        assert!(takes(&[800.0], false), "again after the hand");
        // The hand moved it in an app. CatosTV comes back with the pointer
        // where it was left there.
        let gone = with(&mut p, &ctx, vec![Event::PointerGone]).0;
        assert!(!m.takes(&gone, false));
        let mut takes = |places: &[f32], hand| {
            let f = frame(&mut p, &ctx, places).0;
            m.takes(&f, hand)
        };
        assert!(!takes(&[200.0], false));
        assert!(!takes(&[], false));
        assert!(takes(&[204.0], false));
    }

    #[test]
    fn a_button_counts_when_it_is_let_go_of() {
        use PointerButton::{Primary, Secondary};
        let ctx = egui::Context::default();
        let mut p = Pointer::new();
        let does = |p: &mut Pointer, button, pressed| {
            let event = Event::PointerButton {
                pos: pos2(300.0, 300.0),
                button,
                pressed,
                modifiers: Default::default(),
            };
            let f = with(p, &ctx, vec![event]).0;
            (f.click.is_some(), f.back)
        };
        // Both are down for a moment.
        assert_eq!(does(&mut p, Primary, true), (false, false));
        assert_eq!(does(&mut p, Secondary, true), (false, false));
        assert_eq!(does(&mut p, Primary, false), (true, false));
        assert_eq!(does(&mut p, Secondary, false), (false, true));
        // This one went down while the picture was black.
        does(&mut p, Primary, true);
        p.let_go();
        assert_eq!(does(&mut p, Primary, false), (false, false));
        does(&mut p, Primary, true);
        assert_eq!(does(&mut p, Primary, false), (true, false));
    }

    #[test]
    fn the_least_touch_lights_a_dark_screen() {
        let ctx = egui::Context::default();
        let mut p = Pointer::new();
        frame(&mut p, &ctx, &[500.0]);
        // Reported again, and nothing at all.
        assert!(!frame(&mut p, &ctx, &[500.0]).0.stirs);
        assert!(!frame(&mut p, &ctx, &[]).0.stirs);
        // Somebody bumps against the table, even if the mouse is back where
        // it was a moment later.
        for places in [&[501.0][..], &[500.0], &[499.0, 500.0]] {
            let f = frame(&mut p, &ctx, places).0;
            assert!(f.stirs && !f.moves, "{places:?}");
        }
        let wheel = Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 3.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        };
        let f = with(&mut p, &ctx, vec![wheel]).0;
        assert!(f.stirs && f.wheel == 0, "less than a step");
        let middle = Event::PointerButton {
            pos: pos2(500.0, 300.0),
            button: PointerButton::Middle,
            pressed: true,
            modifiers: Default::default(),
        };
        let f = with(&mut p, &ctx, vec![middle]).0;
        assert!(f.stirs && f.click.is_none() && !f.back);
        let key = Event::Key {
            key: egui::Key::F9,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        assert!(with(&mut p, &ctx, vec![key]).0.stirs);
    }

    #[test]
    fn whoever_starts_the_screensaver_may_put_the_remote_down() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut d = PutDown::default();
        // It came by itself: whatever moves is somebody.
        assert!(d.is_back(at(0)));
        // The remote that started it is still in the hand.
        d.begin(at(100));
        for secs in [100, 101, 105, 114, 123] {
            assert!(!d.is_back(at(secs)), "{secs}");
        }
        // They want the TV back.
        assert!(d.is_back(at(133)));
        assert!(d.is_back(at(134)));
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
