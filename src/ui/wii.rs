//! Settings → Bluetooth → Wii Remote: the dialogs (the pages are ordinary
//! settings rows). Pure presentation of `catostv_core::shell::wii`, like the
//! rest of `ui`.
//!
//! The remote is drawn here, in shapes: one picture for all dialogs, whose
//! buttons light up while they are held. Its measures are millimetres of the
//! real thing.

use super::shell::{
    C, ShellView, focus_t, list_modal_h, modal_header, modal_list, status_line, tr,
};
use crate::canvas::ease_out;
use crate::hand::{self, Look, Pose};
use crate::icons;
use crate::theme::{self, Weight};
use crate::widgets::{self, ButtonStyle, ListRow};
use catostv_core::settings::RowKind;
use catostv_core::shell::wii::{
    CalibrationStep, IR_MISSING, LEAVE_TEST_SECS, RUMBLE_MS, WII_HELP, WiiAsk, WiiCalibration,
    WiiChange, WiiChoice, WiiDialog, WiiPairStep, action_text, battery_text, conflicts,
    group_actions, profile_text, test_remote, trigger_text, triggers_text, wii_remotes,
};
use catostv_core::shell::{self, Target};
use catostv_core::wiimote::action::{Action, Group};
use catostv_core::wiimote::bindings::Trigger;
use catostv_core::wiimote::button::{Button, ButtonSet, Part};
use catostv_core::wiimote::config::Bar;
use catostv_core::wiimote::device::Extension;
use catostv_core::wiimote::pairing::PairError;
use catostv_core::wiimote::pointer::targets;
use catostv_core::wiimote::profile::Conflict;
use catostv_core::wiimote::seat::Id;
use catostv_core::wiimote::status::{Infrared, LIGHTS_RUN, LIGHTS_STEP, Remote};
use eframe::egui::{self, Align2, Color32};

pub fn draw(c: &C, v: &ShellView, d: &WiiDialog) {
    match d {
        WiiDialog::Pair { step, index, .. } => pair(c, v, d, step, *index),
        WiiDialog::Remote { address, index } => remote_sheet(c, v, d, address, *index),
        WiiDialog::Ask { ask, index } => question(c, v, d, ask, *index),
        WiiDialog::Test {
            address,
            index,
            leaving,
        } => test(c, v, d, address.as_deref(), *index, *leaving),
        WiiDialog::Calibrate(cal) => calibration(c, v, d, cal),
        WiiDialog::Help { index } => help(c, v, *index),
        WiiDialog::Control {
            profile,
            trigger,
            index,
        } => control(c, v, d, profile, *trigger, *index),
        WiiDialog::Groups { change, index } => groups(c, v, change, *index),
        WiiDialog::Actions {
            change,
            group,
            index,
        } => actions(c, v, change, *group, *index),
        WiiDialog::Press {
            action,
            down,
            seen,
            note,
            index,
            ..
        } => press(
            c,
            v,
            d,
            action,
            down.iter().chain(seen.iter()),
            *note,
            *index,
        ),
        WiiDialog::Confirm {
            change,
            action,
            trigger,
            index,
        } => confirm(c, v, d, change, action, *trigger, *index),
        WiiDialog::Name { copy, osk, .. } => name(c, *copy, osk),
    }
}

/// Which dialog this is: another one comes in with the shared animation, a
/// step of the same one does not.
pub fn kind(d: &WiiDialog) -> usize {
    match d {
        WiiDialog::Pair { .. } => 1,
        WiiDialog::Remote { .. } => 2,
        WiiDialog::Ask { .. } => 3,
        WiiDialog::Test { .. } => 4,
        WiiDialog::Calibrate(cal) => match cal.step {
            CalibrationStep::Bar => 5,
            CalibrationStep::Aim(_) => 6,
            CalibrationStep::Check => 7,
        },
        WiiDialog::Help { .. } => 8,
        WiiDialog::Control { .. } => 9,
        WiiDialog::Groups { .. } => 10,
        WiiDialog::Actions { .. } => 11,
        WiiDialog::Press { .. } => 12,
        WiiDialog::Confirm { .. } => 13,
        WiiDialog::Name { .. } => 14,
    }
}

// ---------------------------------------------------------------- pieces

/// A sheet in the middle of the screen with a title. Returns its left edge
/// and where its contents begin.
fn sheet(c: &C, w: f32, h: f32, icon: &str, title: &str) -> (f32, f32) {
    let m = widgets::modal(c, w, h);
    c.hit(m, Target::Item(usize::MAX));
    let (mx, my) = c.to_design(m.min);
    (mx, modal_header(c, mx, my, Some(icon), title, w))
}

fn style(choice: WiiChoice) -> ButtonStyle {
    if choice.is_danger() {
        ButtonStyle::Danger
    } else if choice.is_primary() {
        ButtonStyle::Primary
    } else {
        ButtonStyle::Secondary
    }
}

/// The dialog's buttons side by side. Returns where the next thing may be.
fn button_row(c: &C, v: &ShellView, d: &WiiDialog, index: usize, x: f32, y: f32) -> f32 {
    let mut x = x;
    for (k, choice) in d.choices(v.ctx).into_iter().enumerate() {
        let label = tr(choice.label());
        let w = (c.text_width(&label, 16.0, Weight::Semibold) + 56.0).max(136.0);
        let rect = c.r(x, y, w, 52.0);
        let t = focus_t(c, ("wii-button", k), index == k);
        widgets::button(c, rect, &label, style(choice), t);
        c.hit(rect, Target::Item(k));
        x += w + 14.0;
    }
    x
}

/// The same, one below the other.
fn buttons(c: &C, v: &ShellView, d: &WiiDialog, index: usize, x: f32, y: f32, w: f32) {
    for (k, choice) in d.choices(v.ctx).into_iter().enumerate() {
        let rect = c.r(x, y + k as f32 * 62.0, w, 52.0);
        let t = focus_t(c, ("wii-choice", k), index == k);
        match (choice, d) {
            (WiiChoice::When, WiiDialog::Confirm { trigger, .. }) => {
                pressed_or_held(c, (x, y + k as f32 * 62.0), w, trigger.hold, t);
            }
            _ => widgets::button(c, rect, &tr(choice.label()), style(choice), t),
        }
        c.hit(rect, Target::Item(k));
    }
}

/// A switch with two names: OK goes from one to the other.
fn pressed_or_held(c: &C, (x, y): (f32, f32), w: f32, held: bool, t: f32) {
    widgets::button(c, c.r(x, y, w, 52.0), "", ButtonStyle::Secondary, t);
    let half = (w - 12.0) / 2.0;
    let k = c.anim("wii-when", if held { 1.0 } else { 0.0 });
    let knob = c.r(x + 6.0 + half * k, y + 6.0, half, 40.0);
    c.fill(
        knob,
        20.0,
        theme::accent_a(if theme::flat() { 110 } else { 90 }),
    );
    c.outline(knob, 20.0, 1.0, theme::accent_a(150));
    for (i, text) in ["When pressed", "When held"].into_iter().enumerate() {
        let on = held == (i == 1);
        c.text(
            x + 6.0 + half * (i as f32 + 0.5),
            y + 26.0,
            Align2::CENTER_CENTER,
            &c.fit(&tr(text), half - 16.0, 16.0, Weight::Semibold),
            16.0,
            if on { theme::text() } else { theme::text3() },
            Weight::Semibold,
        );
    }
}

fn line(c: &C, x: f32, y: f32, text: &str, size: f32, color: Color32, weight: Weight) {
    c.text(x, y, Align2::LEFT_CENTER, text, size, color, weight);
}

/// Running text. Returns its height.
fn prose(c: &C, x: f32, y: f32, w: f32, text: &str, color: Color32) -> f32 {
    c.paragraph(x, y, w, text, 17.0, color, Weight::Regular)
}

fn ir_colour(ir: Infrared) -> Option<theme::Rgb> {
    match ir {
        Infrared::Signal => Some(theme::SUCCESS),
        Infrared::NoSignal => Some(theme::WARNING),
        Infrared::Failed => Some(theme::DANGER),
        Infrared::Unused => None,
    }
}

/// How far a remote is turned.
fn turned(degrees: f64) -> String {
    // (Not "-0".)
    format!("{}°", degrees.round() as i32)
}

/// Four bars, as many as the remote reports; none drawn when it does not.
fn battery(c: &C, x: f32, cy: f32, bars: Option<u8>) -> f32 {
    let edge = theme::text2();
    c.outline(c.r(x, cy - 9.0, 40.0, 18.0), 5.0, 1.5, edge);
    c.fill(c.r(x + 41.5, cy - 3.5, 3.0, 7.0), 1.5, edge);
    let Some(bars) = bars else {
        c.segment((x + 13.0, cy), (x + 27.0, cy), 2.0, theme::text3());
        return x + 54.0;
    };
    let color = match bars {
        0 => theme::rgb(theme::DANGER),
        1 => theme::rgb(theme::WARNING),
        _ => theme::rgb(theme::SUCCESS),
    };
    for i in 0..bars.min(4) {
        let bar = c.r(x + 4.0 + f32::from(i) * 8.2, cy - 5.5, 6.6, 11.0);
        c.fill(bar, 1.8, color);
    }
    x + 54.0
}

/// The four lights of a remote.
fn lights(c: &C, x: f32, cy: f32, on: impl Fn(u8) -> bool) -> f32 {
    for i in 0..4 {
        let cx = x + 5.0 + f32::from(i) * 17.0;
        if on(i + 1) {
            c.glow(cx, cy, 12.0, LIGHT, 120);
            c.fill(c.r(cx - 5.0, cy - 5.0, 10.0, 10.0), 3.0, theme::rgb(LIGHT));
        } else {
            let off = c.r(cx - 5.0, cy - 5.0, 10.0, 10.0);
            c.fill(off, 3.0, theme::rgba(theme::WHITE, 34));
        }
    }
    x + 4.0 * 17.0 + 8.0
}

/// Pressed SYNC: all four blink.
fn blinking(now: f64) -> bool {
    (now * 2.6).fract() < 0.5
}

// --------------------------------------------------- picture of a remote

const LIGHT: theme::Rgb = (74, 172, 255);
/// White plastic, in every theme.
const BODY: theme::Rgb = (244, 246, 249);
const BODY_EDGE: theme::Rgb = (196, 205, 214);
const KEY: theme::Rgb = (226, 232, 238);
const KEY_EDGE: theme::Rgb = (182, 193, 204);
const PRINT: theme::Rgb = (112, 126, 140);

/// Pictures of a remote and what hangs on it. `s`: design units per
/// millimetre.
struct Picture<'a> {
    c: &'a C,
    id: &'static str,
    held: ButtonSet,
    s: f32,
}

impl Picture<'_> {
    /// How far a button is lit.
    fn lit(&self, b: Button) -> f32 {
        let on = if self.held.contains(b) { 1.0 } else { 0.0 };
        self.c.anim_ease((self.id, b), on, 0.09)
    }

    /// The colours of a button's face and print.
    fn ink(&self, lit: f32) -> (Color32, Color32) {
        (
            widgets::mix(theme::rgb(KEY), theme::accent(), lit),
            widgets::mix(theme::rgb(PRINT), theme::on_accent(), lit),
        )
    }

    fn print(&self, x: f32, y: f32, text: &str, mm: f32, color: Color32) {
        let size = mm * self.s;
        self.c.text(
            x,
            y,
            Align2::CENTER_CENTER,
            text,
            size,
            color,
            Weight::Semibold,
        );
    }

    fn round(&self, b: Button, x: f32, y: f32, mm: f32, label: &str) {
        let c = self.c;
        let r = mm * self.s;
        let lit = self.lit(b);
        if lit > 0.0 {
            c.glow(x, y, r * 2.2, theme::accent_rgb(), (130.0 * lit) as u8);
        }
        let (face, print) = self.ink(lit);
        c.circle(x, y, r, face);
        c.ring(x, y, r, 1.0, theme::rgb(KEY_EDGE));
        match b {
            Button::Home | Button::ClassicHome => icons::draw(c, "home", x, y, r * 1.25, print),
            Button::Plus | Button::ClassicPlus => icons::draw(c, "plus", x, y, r * 1.1, print),
            Button::Minus | Button::ClassicMinus => {
                c.segment(
                    (x - r * 0.42, y),
                    (x + r * 0.42, y),
                    (r * 0.16).max(1.2),
                    print,
                );
            }
            _ => self.print(x, y, label, mm * 1.15, print),
        }
    }

    /// A button that is wider than high, around (x, y).
    fn bar(&self, b: Button, x: f32, y: f32, w: f32, h: f32, label: &str) {
        let c = self.c;
        let (w, h) = (w * self.s, h * self.s);
        let lit = self.lit(b);
        if lit > 0.0 {
            c.glow(x, y, w.max(h), theme::accent_rgb(), (110.0 * lit) as u8);
        }
        let (face, print) = self.ink(lit);
        let rect = c.r(x - w / 2.0, y - h / 2.0, w, h);
        c.fill(rect, h.min(w) * 0.36, face);
        c.outline(rect, h.min(w) * 0.36, 1.0, theme::rgb(KEY_EDGE));
        self.print(x, y, label, 4.4, print);
    }

    /// A cross of `mm` across around (x, y); its arms are up, down, left,
    /// right.
    fn cross(&self, x: f32, y: f32, mm: f32, arms: [Button; 4]) {
        let c = self.c;
        let (long, wide) = (mm * self.s, mm * self.s * 0.34);
        let whole = [
            c.r(x - wide / 2.0, y - long / 2.0, wide, long),
            c.r(x - long / 2.0, y - wide / 2.0, long, wide),
        ];
        let edge = c.len(1.0);
        for r in whole {
            c.fill(r.expand(edge), wide * 0.22, theme::rgb(KEY_EDGE));
        }
        for r in whole {
            c.fill(r, wide * 0.2, theme::rgb(KEY));
        }
        let arm = (long - wide) / 2.0;
        for (b, (dx, dy)) in arms.into_iter().zip([(0, -1), (0, 1), (-1, 0), (1, 0)]) {
            let (dx, dy) = (dx as f32, dy as f32);
            let at = (wide + arm) / 2.0;
            let (ax, ay) = (x + dx * at, y + dy * at);
            let lit = self.lit(b);
            if lit > 0.0 {
                c.glow(ax, ay, wide * 1.6, theme::accent_rgb(), (130.0 * lit) as u8);
            }
            let (w, h) = if dy == 0.0 { (arm, wide) } else { (wide, arm) };
            let face = widgets::mix(theme::rgb(KEY), theme::accent(), lit);
            c.fill(c.r(ax - w / 2.0, ay - h / 2.0, w, h), wide * 0.2, face);
            let print = widgets::mix(theme::rgb(KEY_EDGE), theme::on_accent(), lit);
            // A small wedge that points outwards.
            let k = wide * 0.2;
            c.polygon(
                &[
                    (ax + dx * k, ay + dy * k),
                    (ax - dx * k * 0.4 + dy * k, ay - dy * k * 0.4 + dx * k),
                    (ax - dx * k * 0.4 - dy * k, ay - dy * k * 0.4 - dx * k),
                ],
                print,
            );
        }
    }

    /// A stick in the middle of its hole, which has a corner for each of
    /// eight directions, `mm` from the middle.
    fn stick(&self, x: f32, y: f32, mm: f32, at: (f64, f64)) {
        let c = self.c;
        let r = mm * self.s;
        let hole = |r: f32| -> [At; 8] {
            std::array::from_fn(|k| {
                let (sin, cos) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                (x + r * sin, y - r * cos)
            })
        };
        c.polygon(&hole(r), theme::rgb(KEY));
        c.closed(&hole(r), 1.0, theme::rgb(KEY_EDGE));
        c.polygon(&hole(r * 0.84), theme::rgb(KEY_EDGE));
        c.polygon_gradient(&hole(r * 0.84), PRINT, 120, 30);
        // Its round top from above, a little hollow.
        let (x, y) = (x + at.0 as f32 * r * 0.34, y + at.1 as f32 * r * 0.34);
        let away = at.0.hypot(at.1).min(1.0) as f32;
        let cap = r * 0.68;
        let lit = |plain: theme::Rgb| widgets::mix(theme::rgb(plain), theme::accent(), away);
        c.circle(x, y + cap * 0.1, cap * 1.05, theme::rgba(theme::BLACK, 50));
        c.circle(x, y, cap, lit(BODY));
        c.ring(x, y, cap, 1.0, theme::rgb(KEY_EDGE));
        c.circle(x, y, cap * 0.7, lit(BODY_EDGE));
        c.circle(x, y + cap * 0.05, cap * 0.65, lit(KEY));
        c.ring(x, y, cap * 0.7, 1.0, theme::rgba(theme::BLACK, 22));
    }

    fn plastic(&self, x: f32, y: f32, w: f32, h: f32, round: f32) {
        let c = self.c;
        let rect = c.r(x, y, w * self.s, h * self.s);
        let round = round * self.s;
        c.soft_shadow(rect, round, 12.0, 6.0, theme::rgba(theme::BLACK, 120));
        c.fill(rect, round, theme::rgb(BODY));
        c.rounded_gradient(rect, round, (120, 142, 164), 0, 46);
        c.outline(rect, round, 1.0, theme::rgb(BODY_EDGE));
    }

    /// Buttons on a side that can't be seen from above: they look out from
    /// under the edge, with their names on what shows, the last one on top.
    /// All in millimetres from (x, y).
    fn tabs(&self, (x, y): At, tabs: &[Tab]) {
        let (c, s) = (self.c, self.s);
        let at = |mm: At| (x + mm.0 * s, y + mm.1 * s);
        for tab in tabs {
            let (lit, (x, y)) = (self.lit(tab.b), at(tab.name));
            if lit > 0.0 {
                c.glow(x, y, 16.0 * s, theme::accent_rgb(), (110.0 * lit) as u8);
            }
        }
        for tab in tabs {
            let (face, print) = self.ink(self.lit(tab.b));
            let [dx, dy, w, h] = tab.rect.map(|mm| mm * s);
            let rect = c.r(x + dx, y + dy, w, h);
            c.fill(rect, tab.round * s, face);
            c.outline(rect, tab.round * s, 1.0, theme::rgb(KEY_EDGE));
            let (x, y) = at(tab.name);
            self.print(x, y, tab.label, 5.2, print);
        }
    }

    /// The front of the remote, `x` its left edge.
    fn remote(&self, x: f32, y: f32, player: impl Fn(u8) -> bool) {
        let c = self.c;
        let s = self.s;
        let trigger = Tab {
            b: Button::B,
            rect: [-7.0, 27.0, 14.0, 17.0],
            round: 3.0,
            name: (-3.4, 35.5),
            label: "B",
        };
        self.tabs((x, y), &[trigger]);
        self.plastic(x, y, WIDTH, LENGTH, 5.0);
        let cx = x + WIDTH / 2.0 * s;
        let at = |dx: f32, dy: f32| (cx + dx * s, y + dy * s);
        let (px, py) = at(-11.6, 8.4);
        c.ring(px, py, 2.6 * s, 1.0, theme::rgb(KEY_EDGE));
        let (dx, dy) = at(0.0, 24.0);
        self.cross(
            dx,
            dy,
            19.0,
            [Button::Up, Button::Down, Button::Left, Button::Right],
        );
        for (b, dx, dy, mm, label) in [
            (Button::A, 0.0, 46.5, 6.4, "A"),
            (Button::Minus, -10.8, 66.0, 3.6, ""),
            (Button::Home, 0.0, 66.0, 3.6, ""),
            (Button::Plus, 10.8, 66.0, 3.6, ""),
            (Button::One, 0.0, 107.0, 4.7, "1"),
            (Button::Two, 0.0, 119.5, 4.7, "2"),
        ] {
            let (bx, by) = at(dx, dy);
            self.round(b, bx, by, mm, label);
        }
        for i in 0..20 {
            let (hx, hy) = at((i % 5) as f32 * 2.6 - 5.2, 80.0 + (i / 5) as f32 * 2.6);
            c.circle(hx, hy, 0.62 * s, theme::rgb(KEY_EDGE));
        }
        for i in 0..4u8 {
            let (lx, ly) = at(f32::from(i) * 6.4 - 9.6, 134.0);
            let lamp = c.r(lx - 1.7 * s, ly - 1.1 * s, 3.4 * s, 2.2 * s);
            if player(i + 1) {
                c.glow(lx, ly, 7.0 * s, LIGHT, 150);
                c.fill(lamp, 0.8 * s, theme::rgb(LIGHT));
            } else {
                c.fill(lamp, 0.8 * s, theme::rgb(KEY_EDGE));
            }
        }
    }

    /// The Nunchuk from above, the middle of its front at (x, y). C and Z
    /// are on that front, Z below C.
    fn nunchuk(&self, x: f32, y: f32, stick: (f64, f64)) {
        let (c, s) = (self.c, self.s);
        let under = Tab {
            b: Button::Z,
            rect: [-8.6, -15.0, 17.2, 24.0],
            round: 4.2,
            name: (0.0, -11.0),
            label: "Z",
        };
        let over = Tab {
            b: Button::C,
            rect: [-5.7, -7.4, 11.4, 16.0],
            round: 5.0,
            name: (0.0, -3.5),
            label: "C",
        };
        self.tabs((x, y), &[under, over]);

        // The sleeve the cable comes out of, with its grooves.
        let grey = theme::rgb(BODY_EDGE);
        let sleeve = |mm: f32, half: f32| [(x - half * s, y + mm * s), (x + half * s, y + mm * s)];
        let ([a, b], [d, e]) = (sleeve(110.0, 4.2), sleeve(NUNCHUK_TAIL, 2.9));
        c.polygon(&[a, b, e, d], theme::rgb(BODY));
        c.closed(&[a, b, e, d], 1.0, grey);
        for mm in [115.4, 118.0, 120.6] {
            let [a, b] = sleeve(mm, 3.4);
            c.segment(a, b, 0.9 * s, grey);
        }

        // All the way round: down the right side, up the left.
        let half: Vec<At> = NUNCHUK
            .map(|c| curve(c).skip(1))
            .into_iter()
            .flatten()
            .collect();
        let outline = |inset: f32| -> Vec<At> {
            let (wide, long) = (1.0 - inset / 19.0, 1.0 - 2.0 * inset / 113.0);
            let place =
                |side: f32, (dx, dy): At| (x + side * dx * wide * s, y + (inset + dy * long) * s);
            let right = half.iter().map(|&at| place(1.0, at));
            let left = half.iter().rev().skip(1).map(|&at| place(-1.0, at));
            right.chain(left).collect()
        };
        let body = outline(0.0);
        for (dy, half, h) in [(0.0, 19.0, 62.0), (40.0, 14.0, 73.0)] {
            let part = c.r(x - half * s, y + dy * s, 2.0 * half * s, h * s);
            let round = half * s;
            c.soft_shadow(part, round, 12.0, 6.0, theme::rgba(theme::BLACK, 80));
        }
        c.polygon(&body, theme::rgb(BODY));
        c.polygon_gradient(&body, (120, 142, 164), 0, 46);
        // Unlike the remote it is round to the sides.
        c.band(&body, &outline(6.5), theme::rgba((120, 142, 164), 84));
        c.closed(&body, 1.0, grey);
        self.stick(x, y + 23.0 * s, 12.5, stick);
    }

    /// The cable of an extension, from (x, y) to the plug in the end of the
    /// remote, whose middle is at `end`.
    fn cable(&self, (x, y): At, end: At) {
        let (c, s) = (self.c, self.s);
        let plug = 6.0;
        let low = end.1 + 14.0 * s;
        let path: Vec<At> =
            curve([(x, y), (x, low), (end.0, low), (end.0, end.1 + plug * s)]).collect();
        c.polyline(&path, 3.6 * s, theme::rgb(KEY_EDGE));
        c.polyline(&path, 2.4 * s, theme::rgb(BODY));
        let rect = c.r(end.0 - 8.0 * s, end.1 - 3.0 * s, 16.0 * s, (3.0 + plug) * s);
        c.fill(rect, 1.8 * s, theme::rgb(BODY));
        c.outline(rect, 1.8 * s, 1.0, theme::rgb(KEY_EDGE));
    }

    fn classic(&self, x: f32, y: f32, sticks: [(f64, f64); 2]) {
        use Button::*;
        let s = self.s;
        let at = |dx: f32, dy: f32| (x + dx * s, y + dy * s);
        for (b, dx, dy, w, label) in [
            (ClassicL, 20.0, 1.5, 30.0, "L"),
            (ClassicR, 104.0, 1.5, 30.0, "R"),
            (ClassicZl, 45.5, 1.5, 13.0, "ZL"),
            (ClassicZr, 78.5, 1.5, 13.0, "ZR"),
        ] {
            let (bx, by) = at(dx, dy);
            self.bar(b, bx, by, w, 8.0, label);
        }
        self.plastic(x, y + 5.0 * s, 124.0, 58.0, 10.0);
        let (dx, dy) = at(22.0, 26.0);
        self.cross(
            dx,
            dy,
            21.0,
            [ClassicUp, ClassicDown, ClassicLeft, ClassicRight],
        );
        for (b, dx, dy, mm, label) in [
            (ClassicX, 102.0, 17.5, 4.6, "X"),
            (ClassicY, 93.0, 26.0, 4.6, "Y"),
            (ClassicA, 111.0, 26.0, 4.6, "A"),
            (ClassicB, 102.0, 34.5, 4.6, "B"),
            (ClassicMinus, 52.0, 22.0, 3.0, ""),
            (ClassicHome, 62.0, 22.0, 3.0, ""),
            (ClassicPlus, 72.0, 22.0, 3.0, ""),
        ] {
            let (bx, by) = at(dx, dy);
            self.round(b, bx, by, mm, label);
        }
        for (dx, value) in [(44.0, sticks[0]), (80.0, sticks[1])] {
            let (sx, sy) = at(dx, 47.0);
            self.stick(sx, sy, 9.2, value);
        }
    }
}

const WIDTH: f32 = 36.2;
const LENGTH: f32 = 148.0;
/// The Classic Controller is shown a little smaller than it is beside them.
const CLASSIC: f32 = 0.74;

type At = (f32, f32);

/// See [`Picture::tabs`]. `rect` is x, y, width and height.
struct Tab {
    b: Button,
    rect: [f32; 4],
    round: f32,
    name: At,
    label: &'static str,
}

/// The right half of a Nunchuk from above, 113 by 38 millimetres like the
/// real one, from the middle of its front to the end of its tail: how far from
/// the middle, and from the front.
const NUNCHUK: [[At; 4]; 4] = [
    [(0.0, 0.0), (8.8, 0.0), (14.2, 2.8), (16.9, 10.5)],
    [(16.9, 10.5), (18.4, 14.8), (19.0, 19.5), (19.0, 25.0)],
    [(19.0, 25.0), (19.0, 29.4), (18.75, 33.4), (18.27, 37.4)],
    [(10.6, 97.0), (9.5, 105.2), (6.2, 113.0), (0.0, 113.0)],
];
/// Where the cable leaves it.
const NUNCHUK_TAIL: f32 = 123.0;

/// Points of a cubic Bézier curve.
fn curve([a, p, q, b]: [At; 4]) -> impl Iterator<Item = At> {
    const STEPS: u8 = 24;
    (0..=STEPS).map(move |i| {
        let t = f32::from(i) / f32::from(STEPS);
        let u = 1.0 - t;
        let at = |a: f32, p: f32, q: f32, b: f32| {
            u * u * u * a + 3.0 * u * u * t * p + 3.0 * u * t * t * q + t * t * t * b
        };
        (at(a.0, p.0, q.0, b.0), at(a.1, p.1, q.1, b.1))
    })
}

/// What is drawn next to the remote: what is plugged into it, or what the
/// buttons in question belong to.
fn beside(held: ButtonSet, remote: Option<&Remote>) -> Extension {
    match remote.map_or(Extension::None, |r| r.extension) {
        Extension::None if held.part() == Some(Part::Classic) => Extension::Classic,
        Extension::None if held.contains(Button::C) || held.contains(Button::Z) => {
            Extension::Nunchuk
        }
        e => e,
    }
}

/// Seconds since a count last went up.
fn since(c: &C, what: &'static str, count: u32) -> f64 {
    let now = c.ctx.input(|i| i.time);
    let key = egui::Id::new(("wii-since", what));
    c.ctx.data_mut(|d| {
        let last = d.get_temp_mut_or_insert_with(key, || (count, f64::NEG_INFINITY));
        if last.0 != count {
            *last = (count, now);
        }
        now - last.1
    })
}

/// A remote that is asked to rumble or to run its lights does it in the
/// picture as well: how far it is off its place, and the light that is on.
fn answers(c: &C, v: &ShellView, r: &Remote) -> (f32, Id) {
    let tried = v.shell.wii_tried;
    let rumble = since(c, "rumble", tried.rumble) * 1000.0 / f64::from(RUMBLE_MS);
    let step = since(c, "lights", tried.lights) / LIGHTS_STEP.as_secs_f64();
    let shaking = r.rumble && rumble < 1.0;
    let light = LIGHTS_RUN.get(step as usize).filter(|_| r.lights);
    if shaking || light.is_some() {
        c.ctx.request_repaint();
    }
    let off = if shaking {
        (rumble * 60.0).sin() * 3.0
    } else {
        0.0
    };
    (off as f32, light.copied().unwrap_or(r.id))
}

/// The remote, and beside it what is plugged into it. `light`: the one that
/// is on. Returns where the pictures end.
fn pictures(
    c: &C,
    id: &'static str,
    (x, y): (f32, f32),
    h: f32,
    held: ButtonSet,
    remote: Option<&Remote>,
    light: Option<Id>,
) -> f32 {
    let s = h / LENGTH;
    let p = Picture { c, id, held, s };
    let mut end = x + WIDTH * s;
    let beside = beside(held, remote);
    let nunchuk = (end + 30.0 + 19.0 * s, y + 17.0 * s);
    if beside == Extension::Nunchuk {
        let tail = (nunchuk.0, nunchuk.1 + (NUNCHUK_TAIL - 1.0) * s);
        p.cable(tail, (x + WIDTH / 2.0 * s, y + h));
    }
    p.remote(x, y, |n| light == Some(n));
    let sticks = remote.map_or([(0.0, 0.0); 2], |r| r.sticks);
    match beside {
        Extension::Nunchuk => {
            p.nunchuk(nunchuk.0, nunchuk.1, sticks[0]);
            end += 30.0 + 38.0 * s;
        }
        Extension::Classic => {
            let p = Picture {
                s: s * CLASSIC,
                ..p
            };
            p.classic(end + 30.0, y + 30.0 * s, sticks);
            end += 30.0 + 124.0 * p.s;
        }
        Extension::None | Extension::Other => {}
    }
    end
}

/// The back of the remote without its battery cover, and where to press.
fn sync_picture(c: &C, x: f32, y: f32, h: f32, now: f64) {
    let s = h / LENGTH;
    let p = Picture {
        c,
        id: "wii-sync",
        held: ButtonSet::EMPTY,
        s,
    };
    p.plastic(x, y, WIDTH, LENGTH, 5.0);
    let cx = x + WIDTH / 2.0 * s;
    // The trigger.
    let b = c.r(cx - 8.0 * s, y + 22.0 * s, 16.0 * s, 24.0 * s);
    c.fill(b, 5.0 * s, theme::rgb(KEY));
    c.outline(b, 5.0 * s, 1.0, theme::rgb(KEY_EDGE));
    p.print(cx, y + 34.0 * s, "B", 6.0, theme::rgb(PRINT));
    // The battery compartment.
    let tray = c.r(cx - 14.0 * s, y + 66.0 * s, 28.0 * s, 66.0 * s);
    c.fill(tray, 3.0 * s, theme::rgb((62, 70, 80)));
    c.outline(tray, 3.0 * s, 1.0, theme::rgb((38, 44, 52)));
    for side in [-1.0, 1.0] {
        let cell = c.r(
            cx + side * 6.4 * s - 5.4 * s,
            y + 69.0 * s,
            10.8 * s,
            48.0 * s,
        );
        c.fill(cell, 1.8 * s, theme::rgb((150, 160, 172)));
        c.rounded_gradient(cell, 1.8 * s, theme::BLACK, 0, 70);
        let end = c.r(
            cx + side * 6.4 * s - 5.4 * s,
            y + 69.0 * s,
            10.8 * s,
            11.0 * s,
        );
        c.fill(end, 1.8 * s, theme::rgb((206, 170, 92)));
    }
    let (rx, ry) = (cx, y + 124.6 * s);
    let k = (now * 0.8).fract() as f32;
    let red: theme::Rgb = (232, 52, 52);
    c.ring(
        rx,
        ry,
        (3.4 + 11.0 * ease_out(k)) * s,
        2.0,
        theme::rgba(red, (220.0 * (1.0 - k)) as u8),
    );
    c.glow(rx, ry, 11.0 * s, red, 90);
    c.circle(rx, ry, 3.4 * s, theme::rgb(red));
    c.ring(rx, ry, 3.4 * s, 1.0, theme::rgb((130, 20, 20)));
    // Its name, at the end of a line.
    let (lx, ly) = (x + (WIDTH + 9.0) * s, ry);
    let ink = theme::rgb(red);
    c.segment((rx + 5.2 * s, ry), (lx, ly), 1.6, ink);
    line(c, lx + 8.0, ly, "SYNC", 17.0, ink, Weight::Semibold);
    c.ctx.request_repaint();
}

/// What the infrared camera sees. A person's view: x to the right, y up.
fn infrared(c: &C, (x, y): (f32, f32), w: f32, r: &Remote) {
    let h = w * 0.75;
    let view = c.r(x, y, w, h);
    c.fill(view, 18.0, theme::rgb((9, 12, 18)));
    let c = &c.clipped(x, y, w, h);
    let grid = theme::rgba(theme::WHITE, 16);
    c.segment((x + w / 2.0, y), (x + w / 2.0, y + h), 1.0, grid);
    c.segment((x, y + h / 2.0), (x + w, y + h / 2.0), 1.0, grid);
    c.outline(view, 18.0, 1.0, theme::border_hi());
    let dots: Vec<(f32, f32)> = r
        .dots
        .iter()
        .map(|&(dx, dy)| {
            (
                x + dx as f32 / 1023.0 * w,
                y + (1.0 - dy as f32 / 767.0) * h,
            )
        })
        .collect();
    if r.bar
        && let [a, b, ..] = dots[..]
    {
        c.segment(a, b, 2.0, theme::accent_a(150));
    }
    let light: theme::Rgb = (196, 150, 255);
    for (dx, dy) in &dots {
        c.glow(*dx, *dy, 34.0, light, 150);
        c.circle(*dx, *dy, 6.0, theme::rgb((250, 244, 255)));
    }
    if dots.is_empty() {
        c.text(
            x + w / 2.0,
            y + h / 2.0,
            Align2::CENTER_CENTER,
            &tr(r.infrared().label()),
            16.0,
            theme::text3(),
            Weight::Medium,
        );
    }
}

/// The hand, as the picture of the setting that is about it.
pub fn hand_badge(c: &C, cx: f32, cy: f32, t: f32) {
    let tip = c.p(cx - 4.0, cy - 21.0 - t);
    hand::draw(c, tip, Look::new(Pose::Point, 1, 46.0));
}

// --------------------------------------------------------------- pairing

/// One of the numbered steps. Returns where the next one goes.
fn step_line(c: &C, x: f32, y: f32, w: f32, n: usize, text: &str) -> f32 {
    c.circle(x + 13.0, y + 11.0, 13.0, theme::accent_a(46));
    c.text(
        x + 13.0,
        y + 11.0,
        Align2::CENTER_CENTER,
        &n.to_string(),
        14.0,
        theme::accent(),
        Weight::Semibold,
    );
    let h = c.paragraph(
        x + 40.0,
        y,
        w - 40.0,
        text,
        18.0,
        theme::text(),
        Weight::Medium,
    );
    y + h.max(22.0) + 18.0
}

fn pair(c: &C, v: &ShellView, d: &WiiDialog, step: &WiiPairStep, index: usize) {
    let w = 800.0;
    let title = match step {
        WiiPairStep::Done { .. } => "Connected",
        WiiPairStep::Waking { .. } => "Wake the remote",
        WiiPairStep::Failed(e) => e.text().0,
        _ => "Connect a Wii Remote",
    };
    let (mx, y) = sheet(c, w, 472.0, "remote", &tr(title));
    let (px, py, ph) = (mx + 64.0, y + 2.0, 270.0);
    let (tx, tw) = (mx + 268.0, w - 268.0 - 40.0);
    let quiet = theme::text2();
    let busy = |y: f32, text: &str| {
        widgets::spinner(c, tx + 11.0, y, 10.0, v.now);
        line(c, tx + 36.0, y, &tr(text), 17.0, quiet, Weight::Medium);
    };
    let status = v.ctx.sys.wii.status.as_ref();
    match step {
        WiiPairStep::Searching => {
            sync_picture(c, px, py, ph, v.now);
            let mut ty = y + 6.0;
            for (i, text) in [
                "Take off the battery cover on the back",
                "Press the red SYNC button once",
                "The four lights blink: stay close to the TV",
            ]
            .into_iter()
            .enumerate()
            {
                ty = step_line(c, tx, ty, tw, i + 1, &tr(text));
            }
            lights(c, tx + 40.0, ty + 4.0, |_| blinking(v.now));
            busy(ty + 56.0, "Looking for a Wii Remote…");
        }
        WiiPairStep::Waking { .. } => {
            let p = Picture {
                c,
                id: "wii-wake",
                held: ButtonSet::EMPTY,
                s: ph / LENGTH,
            };
            p.remote(px, py, |_| blinking(v.now));
            c.paragraph(
                tx,
                y + 6.0,
                tw,
                &tr("Press any button on the remote"),
                22.0,
                theme::text(),
                Weight::Semibold,
            );
            prose(
                c,
                tx,
                y + 48.0,
                tw,
                &tr(
                    "It knows this TV and connects by itself. If it was used with a Wii or another device in between, pair it again.",
                ),
                quiet,
            );
            busy(y + 160.0, "Waiting for the remote…");
        }
        WiiPairStep::Connecting | WiiPairStep::Starting { .. } => {
            let p = Picture {
                c,
                id: "wii-connect",
                held: ButtonSet::EMPTY,
                s: ph / LENGTH,
            };
            p.remote(px, py, |_| blinking(v.now));
            let found = *step == WiiPairStep::Connecting;
            busy(
                y + 18.0,
                if found {
                    "Found a Wii Remote. Connecting…"
                } else {
                    "Connected. Starting its driver…"
                },
            );
        }
        WiiPairStep::Done { address } => {
            let r = status.and_then(|s| s.by_address(address));
            let player = r.map_or(1, |r| r.id);
            // The hand says hello.
            let k = c.appear(("wii-hello", player), 2.6);
            let wave = (k * 3.5 * std::f32::consts::TAU).sin() * (1.0 - k) * 0.3;
            let wrist = c.p(mx + 146.0, y + 236.0);
            hand::draw_at_wrist(c, wrist, Look::new(Pose::Open, player, 226.0).turned(wave));
            let name = r.map_or_else(String::new, |r| tr(r.kind.label()));
            c.text(
                tx,
                y + 18.0,
                Align2::LEFT_CENTER,
                &name,
                22.0,
                theme::text(),
                Weight::Semibold,
            );
            let end = lights(c, tx, y + 58.0, |n| n == player);
            let label = tr("Player %1").replace("%1", &player.to_string());
            line(c, end + 6.0, y + 58.0, &label, 16.0, quiet, Weight::Medium);
            let level = r.and_then(|r| r.battery);
            let text = r.map_or_else(String::new, |r| battery_text(r, &tr));
            let end = battery(c, tx, y + 94.0, level);
            line(c, end + 20.0, y + 94.0, &text, 16.0, quiet, Weight::Medium);
            prose(
                c,
                tx,
                y + 124.0,
                tw,
                &tr(
                    "Point at the TV and the hand follows. That needs a sensor bar with power; the buttons work without one.",
                ),
                quiet,
            );
        }
        WiiPairStep::Failed(e) => {
            match e {
                // Something to do with the remote …
                PairError::NotFound | PairError::Refused | PairError::NoConnection => {
                    sync_picture(c, px, py, ph, v.now);
                }
                // … or nothing at all.
                _ => {
                    let (cx, cy) = (mx + 140.0, y + 120.0);
                    let warn = theme::WARNING;
                    c.circle(cx, cy, 62.0, theme::rgba(warn, 26));
                    c.ring(cx, cy, 62.0, 1.5, theme::rgba(warn, 90));
                    let icon = match e {
                        PairError::NoAdapter | PairError::Off => "bluetooth",
                        _ => "chip",
                    };
                    icons::draw(c, icon, cx, cy, 58.0, theme::rgb(warn));
                }
            }
            c.paragraph(
                tx,
                y + 6.0,
                tw,
                &tr(e.text().1),
                19.0,
                theme::text(),
                Weight::Medium,
            );
        }
    }
    button_row(c, v, d, index, tx, y + 292.0);
}

// ------------------------------------------------------------- one remote

fn remote_sheet(c: &C, v: &ShellView, d: &WiiDialog, address: &str, index: usize) {
    let known = wii_remotes(v.ctx.sys);
    let known = known.iter().find(|r| r.address == address);
    let title = known.map_or_else(|| tr("Wii Remote"), |r| tr(r.kind.label()));
    let n = d.choices(v.ctx).len() as f32;
    let w = 760.0;
    let (mx, y) = sheet(c, w, (108.0 + n * 62.0).max(420.0), "remote", &title);
    let status = v.ctx.sys.wii.status.as_ref();
    let r = status.and_then(|s| s.by_address(address));
    // The Classic Controller is too wide for here; its name is enough.
    let shown = r.cloned().map(|r| Remote {
        extension: match r.extension {
            Extension::Nunchuk => Extension::Nunchuk,
            _ => Extension::None,
        },
        ..r
    });
    let held = shown.as_ref().map_or(ButtonSet::EMPTY, |r| r.buttons);
    let (off, light) = r.map_or((0.0, None), |r| {
        let (off, light) = answers(c, v, r);
        (off, Some(light))
    });
    let at = (mx + 60.0 + off, y + 4.0);
    pictures(c, "wii-sheet", at, 280.0, held, shown.as_ref(), light);
    let x = mx + 262.0;
    let quiet = theme::text2();
    if let Some(known) = known {
        let model = known.kind.revision();
        line(c, x, y + 14.0, model, 15.0, theme::text3(), Weight::Medium);
    }
    let mut ty = y + 50.0;
    if let Some(r) = r {
        let end = lights(c, x, ty, |i| Some(i) == light);
        let label = tr("Player %1").replace("%1", &r.id.to_string());
        line(c, end + 4.0, ty, &label, 16.0, quiet, Weight::Medium);
        ty += 38.0;
        battery(c, x, ty, r.battery);
        ty += 24.0;
        let text = battery_text(r, &tr);
        ty += prose(c, x, ty - 4.0, 200.0, &text, quiet) + 18.0;
        if r.extension != Extension::None {
            line(
                c,
                x,
                ty,
                &tr(r.extension.label()),
                16.0,
                quiet,
                Weight::Medium,
            );
            ty += 32.0;
        }
        let ir = r.infrared();
        if ir != Infrared::Unused {
            c.circle(
                x + 5.0,
                ty,
                5.0,
                theme::rgb(ir_colour(ir).unwrap_or(theme::WARNING)),
            );
            prose(c, x + 18.0, ty - 10.0, 184.0, &tr(ir.label()), quiet);
        }
    } else {
        let text = match known {
            Some(k) if k.unpaired => "Pair again",
            Some(k) if k.connected => "Connected",
            _ => "Not connected",
        };
        line(c, x, ty, &tr(text), 17.0, quiet, Weight::Medium);
    }
    buttons(c, v, d, index, mx + w - 268.0, y, 236.0);
}

fn question(c: &C, v: &ShellView, d: &WiiDialog, ask: &WiiAsk, index: usize) {
    let config = &v.ctx.sys.wii.config;
    let named = |text: &str, id: &str| {
        let name = config
            .get(id)
            .map_or_else(String::new, |p| profile_text(p, &tr));
        tr(text).replace("%1", &name)
    };
    let (icon, title, text) = match ask {
        WiiAsk::Forget(_) => (
            "trash",
            tr("Forget this remote?"),
            tr(
                "To use it again, connect it with SYNC. Your button profiles are kept unless you reset them too.",
            ),
        ),
        WiiAsk::DeleteProfile(id) => (
            "trash",
            named("Delete \"%1\"?", id),
            tr("Apps that use this profile go back to the default one."),
        ),
        WiiAsk::ResetProfile(id) => (
            "refresh",
            named("Reset \"%1\"?", id),
            tr("Its buttons do what they did in the beginning."),
        ),
        WiiAsk::ResetPointer => (
            "refresh",
            tr("Reset the pointer?"),
            tr("Speed, filters and calibration go back to the start."),
        ),
    };
    let n = d.choices(v.ctx).len() as f32;
    let w = 560.0;
    let (mx, y) = sheet(c, w, 92.0 + 84.0 + n * 62.0 + 26.0, icon, &title);
    prose(c, mx + 36.0, y, w - 72.0, &text, theme::text2());
    buttons(c, v, d, index, mx + 32.0, y + 84.0, w - 64.0);
}

// ------------------------------------------------------------------- test

fn test(
    c: &C,
    v: &ShellView,
    d: &WiiDialog,
    address: Option<&str>,
    index: usize,
    leaving: Option<f64>,
) {
    let status = v.ctx.sys.wii.status.as_ref();
    let r = test_remote(status, address);
    let w = 1100.0;
    let title = r.map_or_else(|| tr("Test the remote"), |r| tr(r.kind.label()));
    let (mx, y) = sheet(c, w, 636.0, "remote", &title);
    let bottom = y + 460.0;
    let Some(r) = r else {
        prose(
            c,
            mx + 36.0,
            y,
            w - 72.0,
            &tr("Not connected. Press any button on the remote."),
            theme::text2(),
        );
        button_row(c, v, d, index, mx + 36.0, bottom);
        return;
    };
    let quiet = theme::text2();
    let (off, light) = answers(c, v, r);
    let at = (mx + 66.0 + off, y);
    let end = pictures(c, "wii-test", at, 410.0, r.buttons, Some(r), Some(light)) - off;

    // What it says about itself.
    let vx = mx + 640.0;
    let (fx, fy) = match r.extension {
        // Under the wide one.
        Extension::Classic => (mx + 206.0, y + 266.0),
        _ => (end + 40.0, y + 6.0),
    };
    let fact = |k: usize, label: &str, value: &str| {
        let fy = fy + k as f32 * 34.0;
        line(
            c,
            fx,
            fy + 10.0,
            &tr(label),
            15.0,
            theme::text3(),
            Weight::Regular,
        );
        let room = vx - 24.0 - (fx + 120.0);
        let value = c.fit(value, room, 16.0, Weight::Medium);
        line(
            c,
            fx + 120.0,
            fy + 10.0,
            &value,
            16.0,
            theme::text(),
            Weight::Medium,
        );
    };
    let profile = v.ctx.sys.wii.config.get(&r.profile);
    let profile = profile.map_or_else(String::new, |p| profile_text(p, &tr));
    let extension = match r.extension {
        Extension::None => tr("None"),
        e => tr(e.label()),
    };
    fact(0, "Extension", &extension);
    fact(
        1,
        "MotionPlus",
        &tr(if r.motionplus { "Yes" } else { "No" }),
    );
    fact(2, "Turned by", &turned(r.roll));
    fact(3, "Profile", &profile);
    let by = fy + 4.0 * 34.0 + 12.0;
    let end = battery(c, fx, by, r.battery);
    let text = battery_text(r, &tr);
    line(c, end + 16.0, by, &text, 15.0, quiet, Weight::Medium);

    infrared(c, (vx, y), 420.0, r);
    let ir = r.infrared();
    let under = y + 331.0;
    let dot = ir_colour(ir).map_or(theme::text3(), theme::rgb);
    c.circle(vx + 8.0, under + 11.0, 5.5, dot);
    let label = tr(ir.label());
    line(
        c,
        vx + 24.0,
        under + 11.0,
        &label,
        17.0,
        theme::text(),
        Weight::Medium,
    );
    let about = match ir {
        Infrared::NoSignal | Infrared::Failed => tr(IR_MISSING),
        _ => tr("Move the remote: the hand shows where it points"),
    };
    prose(c, vx, under + 32.0, 420.0, &about, quiet);

    let end = button_row(c, v, d, index, mx + 36.0, bottom);
    // With the remote itself: 1 and 2 are the first two buttons.
    line(
        c,
        end + 12.0,
        bottom + 26.0,
        &tr("Hold B to leave"),
        15.0,
        theme::text3(),
        Weight::Regular,
    );
    // What was asked of it and cannot be.
    let tried = v.shell.wii_tried;
    let cannot = if tried.rumble > 0 && !r.rumble {
        Some("This remote can't rumble")
    } else if tried.lights > 0 && !r.lights {
        Some("Its lights can't be switched")
    } else {
        None
    };
    if let Some(text) = cannot {
        c.circle(vx + 8.0, bottom + 26.0, 5.5, theme::rgb(theme::WARNING));
        line(
            c,
            vx + 24.0,
            bottom + 26.0,
            &tr(text),
            16.0,
            quiet,
            Weight::Medium,
        );
    }
    if let Some(since) = leaving {
        let now = c.ctx.input(|i| i.time);
        let k = ((now - since) / LEAVE_TEST_SECS).clamp(0.0, 1.0) as f32;
        let bar = c.r(end + 12.0, bottom + 42.0, 150.0, 4.0);
        c.fill(bar, 2.0, theme::rgba(theme::WHITE, 30));
        c.fill(
            c.r(end + 12.0, bottom + 42.0, 150.0 * k, 4.0),
            2.0,
            theme::accent(),
        );
    }
}

// ------------------------------------------------------------ calibration

/// A TV with the sensor bar where it says.
fn tv_picture(c: &C, x: f32, y: f32, w: f32, bar: Bar) {
    let h = w * 9.0 / 16.0;
    let screen = c.r(x, y, w, h);
    c.fill(screen, 8.0, theme::rgb((14, 18, 26)));
    c.outline(screen, 8.0, 2.0, theme::text3());
    let by = match bar {
        Bar::Above => y - 14.0,
        Bar::Below => y + h + 6.0,
    };
    let (bw, cx) = (w * 0.34, x + w / 2.0);
    c.fill(
        c.r(cx - bw / 2.0, by, bw, 8.0),
        4.0,
        theme::rgb((58, 66, 78)),
    );
    for side in [-1.0, 1.0] {
        let lx = cx + side * (bw / 2.0 - 7.0);
        c.glow(lx, by + 4.0, 16.0, (196, 150, 255), 190);
        c.circle(lx, by + 4.0, 2.6, theme::rgb((250, 244, 255)));
    }
}

fn calibration(c: &C, v: &ShellView, d: &WiiDialog, cal: &WiiCalibration) {
    let status = v.ctx.sys.wii.status.as_ref();
    let main = status.and_then(|s| s.main());
    match cal.step {
        CalibrationStep::Bar => {
            let w = 700.0;
            let (mx, y) = sheet(c, w, 430.0, "target", &tr("Where is the sensor bar?"));
            for (k, bar) in [Bar::Above, Bar::Below].into_iter().enumerate() {
                let x = mx + 36.0 + k as f32 * 322.0;
                let rect = c.r(x, y, 306.0, 226.0);
                let t = focus_t(c, ("wii-bar", k), cal.index == k);
                widgets::card(c, rect, 22.0, t);
                tv_picture(c, x + 63.0, y + 34.0, 180.0, bar);
                c.text(
                    x + 153.0,
                    y + 192.0,
                    Align2::CENTER_CENTER,
                    &tr(bar.label()),
                    18.0,
                    theme::text(),
                    Weight::Semibold,
                );
                c.hit(rect, Target::Item(k));
            }
            let rect = c.r(mx + 36.0, y + 250.0, 160.0, 52.0);
            let t = focus_t(c, ("wii-bar", 2usize), cal.index == 2);
            widgets::button(c, rect, &tr("Cancel"), ButtonStyle::Secondary, t);
            c.hit(rect, Target::Item(2));
        }
        CalibrationStep::Aim(at) => {
            // The targets are places on the whole screen, whatever part of
            // it the interface uses.
            c.fill(c.screen, 0.0, theme::rgba(theme::BLACK, 238));
            c.hit(c.screen, Target::Item(usize::MAX));
            for (k, (fx, fy)) in targets(cal.bar).into_iter().enumerate() {
                let p = c.screen.min
                    + eframe::egui::vec2(
                        c.screen.width() * fx as f32,
                        c.screen.height() * fy as f32,
                    );
                let (x, y) = c.to_design(p);
                target(c, x, y, k == at, k < at, v.now);
            }
            let middle = |y: f32, text: &str, size: f32, color: Color32, weight: Weight| {
                c.text(640.0, y, Align2::CENTER_CENTER, text, size, color, weight);
            };
            let count = tr("%1 of 4").replace("%1", &(at + 1).to_string());
            middle(286.0, &count, 16.0, theme::text3(), Weight::Medium);
            let ask = tr("Point at the target and press A");
            middle(322.0, &ask, 28.0, theme::text(), Weight::Semibold);
            let hint = tr("Sit where you usually do. B goes back.");
            middle(360.0, &hint, 17.0, theme::text2(), Weight::Regular);
            let ir = main.map_or(Infrared::NoSignal, Remote::infrared);
            let label = tr(ir.label());
            let dot = ir_colour(ir);
            let cw = widgets::chip_width(c, &label, dot.is_some());
            widgets::chip(c, 640.0 - cw / 2.0, 392.0, &label, dot);
            if let Some(note) = cal.note {
                let warn = theme::rgb(theme::WARNING);
                middle(446.0, &tr(note), 17.0, warn, Weight::Medium);
            }
            let rect = c.r(560.0, 484.0, 160.0, 52.0);
            let t = focus_t(c, "wii-aim-cancel", cal.index == 0);
            widgets::button(c, rect, &tr("Cancel"), ButtonStyle::Secondary, t);
            c.hit(rect, Target::Item(0));
        }
        CalibrationStep::Check => {
            let w = 620.0;
            let (mx, y) = sheet(c, w, 250.0, "target", &tr("Is the hand where you point?"));
            prose(
                c,
                mx + 36.0,
                y - 2.0,
                w - 72.0,
                &tr(
                    "Try it on these buttons. It is saved already; Undo brings the old setting back.",
                ),
                theme::text2(),
            );
            button_row(c, v, d, cal.index, mx + 36.0, y + 72.0);
        }
    }
}

fn target(c: &C, x: f32, y: f32, now_here: bool, done: bool, now: f64) {
    if !now_here {
        let color = if done {
            theme::rgb(theme::SUCCESS)
        } else {
            theme::rgba(theme::WHITE, 60)
        };
        c.ring(x, y, 20.0, 2.0, color);
        if done {
            icons::draw(c, "check", x, y, 20.0, color);
        } else {
            c.circle(x, y, 3.0, color);
        }
        return;
    }
    let k = (now * 0.7).fract() as f32;
    let fade = (150.0 * (1.0 - k)) as u8;
    c.ring(x, y, 30.0 + 34.0 * ease_out(k), 2.0, theme::accent_a(fade));
    c.glow(x, y, 70.0, theme::accent_rgb(), 70);
    c.ring(x, y, 30.0, 3.0, theme::rgb(theme::WHITE));
    c.ring(x, y, 15.0, 2.0, theme::accent());
    c.circle(x, y, 5.0, theme::accent());
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let (a, b) = (38.0, 48.0);
        c.segment(
            (x + dx * a, y + dy * a),
            (x + dx * b, y + dy * b),
            2.5,
            theme::rgb(theme::WHITE),
        );
    }
    c.ctx.request_repaint();
}

// ------------------------------------------------------------------- help

fn help(c: &C, v: &ShellView, index: usize) {
    let w = 1080.0;
    let (mx, y) = sheet(c, w, 602.0, "info", &tr("Wii Remote help"));
    let titles: Vec<String> = WII_HELP.iter().map(|(title, _)| tr(title)).collect();
    let rows: Vec<ListRow> = titles.iter().map(|t| ListRow::simple(t)).collect();
    modal_list(c, "wii-help", mx + 32.0, y, 410.0, &rows, index, rows.len());
    let Some((_, text)) = WII_HELP.get(index) else {
        return;
    };
    let (x, tw) = (mx + 482.0, w - 482.0 - 44.0);
    c.paragraph(
        x,
        y + 12.0,
        tw,
        &titles[index],
        21.0,
        theme::text(),
        Weight::Semibold,
    );
    let end = y + 52.0 + prose(c, x, y + 52.0, tw, &tr(text), theme::text2());
    help_picture(c, v, index, (x, end + 26.0), y + 424.0);

    // What this TV knows about itself.
    let sys = v.ctx.sys;
    let good = |ok: bool| Some(if ok { theme::SUCCESS } else { theme::DANGER });
    let mut facts = vec![(
        if !sys.bluetooth.available {
            "No Bluetooth adapter"
        } else if sys.bluetooth.powered {
            "Bluetooth on"
        } else {
            "Bluetooth off"
        },
        good(sys.bluetooth.available && sys.bluetooth.powered),
    )];
    match &sys.wii.status {
        None => facts.push(("Service not running", good(false))),
        Some(s) => facts.extend([
            (
                if s.driver {
                    "Driver found"
                } else {
                    "Driver missing"
                },
                good(s.driver),
            ),
            (
                if s.pointer || s.remotes.is_empty() {
                    "Pointer available"
                } else {
                    "No pointer"
                },
                good(s.pointer || s.remotes.is_empty()),
            ),
            (
                if s.keys || s.remotes.is_empty() {
                    "Keys for apps available"
                } else {
                    "No keys for apps"
                },
                good(s.keys || s.remotes.is_empty()),
            ),
        ]),
    }
    let mut fx = mx + 32.0;
    for (label, dot) in facts {
        fx += widgets::chip(c, fx, y + 446.0, &tr(label), dot) + 10.0;
    }
}

/// What the text is about, in the space down to `bottom`.
fn help_picture(c: &C, v: &ShellView, index: usize, (x, y): (f32, f32), bottom: f32) {
    let h = bottom - y;
    let remote = |held: ButtonSet, extension: Extension, h: f32| {
        let shown = Remote {
            id: 0,
            extension,
            ..Remote::default()
        };
        pictures(
            c,
            "wii-help",
            (x + 40.0, y),
            h,
            held,
            Some(&shown),
            Some(shown.id),
        )
    };
    match index {
        0 => sync_picture(c, x + 40.0, y, h, v.now),
        1 => {
            // Any button: one after the other.
            let all = [
                Button::A,
                Button::One,
                Button::Two,
                Button::Home,
                Button::Up,
            ];
            let now = (v.now * 1.6) as usize % all.len();
            remote(ButtonSet::of(&[all[now]]), Extension::None, h);
        }
        2 | 3 => {
            // The TV, the bar below it, and the remote's view to it.
            let w = (h - 92.0) * 16.0 / 9.0;
            tv_picture(c, x + 30.0, y + 6.0, w, v.ctx.sys.wii.config.pointer.bar);
        }
        5 => {
            // All there is. The cable hangs down a little.
            let h = h * 0.92;
            let end = remote(ButtonSet::EMPTY, Extension::Nunchuk, h);
            let s = h / LENGTH;
            let classic = Picture {
                c,
                id: "wii-help",
                held: ButtonSet::EMPTY,
                s: s * CLASSIC,
            };
            classic.classic(end + 30.0, y + 30.0 * s, [(0.0, 0.0); 2]);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- buttons

/// Keycaps for a control: `[1] + [2]`, after "Hold" when it is held.
/// Returns where they end.
fn keycaps(c: &C, x: f32, cy: f32, t: Trigger) -> f32 {
    let mut x = x;
    if t.hold {
        let hold = tr("Hold %1").replace("%1", "").trim().to_string();
        line(c, x, cy, &hold, 16.0, theme::text2(), Weight::Medium);
        x += c.text_width(&hold, 16.0, Weight::Medium) + 10.0;
    }
    for (i, b) in t.buttons.iter().enumerate() {
        if i > 0 {
            c.text(
                x + 9.0,
                cy,
                Align2::CENTER_CENTER,
                "+",
                16.0,
                theme::text3(),
                Weight::Medium,
            );
            x += 18.0;
        }
        x += widgets::keycap(c, x, cy, &tr(b.label())) + 2.0;
    }
    x
}

fn control(c: &C, v: &ShellView, d: &WiiDialog, profile: &str, t: Trigger, index: usize) {
    let w = match beside(t.buttons, None) {
        Extension::None => 580.0,
        Extension::Classic => 760.0,
        _ => 660.0,
    };
    let (mx, y) = sheet(c, w, 420.0, "remote", &trigger_text(t, &tr));
    let at = (mx + 62.0, y + 2.0);
    pictures(c, "wii-control", at, 286.0, t.buttons, None, None);
    let does = v
        .ctx
        .sys
        .wii
        .config
        .get(profile)
        .and_then(|p| p.action_of(t))
        .map_or_else(String::new, |a| action_text(a, v.ctx, &tr));
    let x = mx + w - 340.0;
    let does = c.fit(&does, 308.0, 19.0, Weight::Medium);
    line(
        c,
        x + 4.0,
        y + 14.0,
        &does,
        19.0,
        theme::accent(),
        Weight::Medium,
    );
    buttons(c, v, d, index, x, y + 44.0, 308.0);
}

fn group_icon(g: Group) -> &'static str {
    match g {
        Group::Navigation => "remote",
        Group::System => "home",
        Group::Media => "play",
        Group::Pointer => "pointer",
        Group::Keyboard => "keyboard",
        Group::Controller => "game",
        Group::Apps => "grid",
    }
}

/// What the control in question does now.
fn now_does<'a>(v: &'a ShellView, change: &WiiChange) -> Option<&'a Action> {
    let p = v.ctx.sys.wii.config.get(&change.profile)?;
    p.action_of(change.control?)
}

/// Under the title of the two lists: whose button, or which profile.
fn about(v: &ShellView, change: &WiiChange) -> String {
    match change.control {
        Some(t) => trigger_text(t, &tr),
        None => v
            .ctx
            .sys
            .wii
            .config
            .get(&change.profile)
            .map_or_else(String::new, |p| profile_text(p, &tr)),
    }
}

fn groups(c: &C, v: &ShellView, change: &WiiChange, index: usize) {
    let w = 560.0;
    let n = Group::ALL.len();
    let h = list_modal_h(n, n);
    let (mx, y) = sheet(c, w, h, "remote", &tr("What should it do?"));
    status_line(c, mx + 36.0, y - 18.0, &about(v, change));
    let now = now_does(v, change);
    let labels: Vec<String> = Group::ALL.iter().map(|g| tr(g.label())).collect();
    let current = tr("Current");
    let rows: Vec<ListRow> = Group::ALL
        .iter()
        .zip(&labels)
        .map(|(g, label)| ListRow {
            icon: Some(group_icon(*g)),
            kind: Some(RowKind::Action),
            value: if now.is_some_and(|a| group_actions(*g, v.ctx).contains(a)) {
                &current
            } else {
                ""
            },
            ..ListRow::simple(label)
        })
        .collect();
    modal_list(c, "wii-groups", mx + 32.0, y, w - 64.0, &rows, index, n);
}

fn actions(c: &C, v: &ShellView, change: &WiiChange, group: Group, index: usize) {
    const VISIBLE: usize = 8;
    let all = group_actions(group, v.ctx);
    let w = 560.0;
    let h = list_modal_h(all.len(), VISIBLE);
    let (mx, y) = sheet(c, w, h, group_icon(group), &tr(group.label()));
    status_line(c, mx + 36.0, y - 18.0, &about(v, change));
    let profile = v.ctx.sys.wii.config.get(&change.profile);
    let now = now_does(v, change);
    let current = tr("Current");
    let labels: Vec<(String, String)> = all
        .iter()
        .map(|a| {
            // Which controls do this already.
            let on: Vec<Trigger> = profile
                .iter()
                .flat_map(|p| &p.bindings)
                .filter(|b| b.action == *a)
                .map(|b| b.trigger)
                .collect();
            let name = match (group, a) {
                (Group::Apps, Action::Launch(id)) => {
                    shell::key_app_name(id, v.ctx).map_or_else(|| tr("App"), str::to_owned)
                }
                _ => action_text(a, v.ctx, &tr),
            };
            let on = if now == Some(a) {
                current.clone()
            } else {
                triggers_text(&on, &tr)
            };
            (name, on)
        })
        .collect();
    let none = tr("No apps");
    let rows: Vec<ListRow> = if labels.is_empty() {
        vec![ListRow {
            disabled: true,
            ..ListRow::simple(&none)
        }]
    } else {
        labels
            .iter()
            .map(|(name, on)| ListRow {
                value: on,
                ..ListRow::simple(name)
            })
            .collect()
    };
    let (id, x) = (("wii-actions", group.label()), mx + 32.0);
    modal_list(c, id.1, x, y, w - 64.0, &rows, index, VISIBLE);
}

fn press(
    c: &C,
    v: &ShellView,
    d: &WiiDialog,
    action: &Action,
    buttons: impl Iterator<Item = Button>,
    note: Option<&str>,
    index: usize,
) {
    let mut lit = ButtonSet::EMPTY;
    buttons.for_each(|b| lit.insert(b));
    let w = 860.0;
    let (mx, y) = sheet(c, w, 462.0, "remote", &tr("Press the button for this"));
    let status = v.ctx.sys.wii.status.as_ref();
    let main = status.and_then(|s| s.main());
    let light = main.map(|r| r.id);
    pictures(
        c,
        "wii-press",
        (mx + 62.0, y + 2.0),
        320.0,
        lit,
        main,
        light,
    );
    let x = mx + 440.0;
    let tw = w - 440.0 - 40.0;
    let what = c.fit(&action_text(action, v.ctx, &tr), tw, 24.0, Weight::Semibold);
    line(
        c,
        x,
        y + 16.0,
        &what,
        24.0,
        theme::accent(),
        Weight::Semibold,
    );
    prose(
        c,
        x,
        y + 46.0,
        tw,
        &tr("Two or three at once work too. Hold Home to cancel."),
        theme::text2(),
    );
    if !lit.is_empty() {
        let t = Trigger {
            buttons: lit,
            hold: false,
        };
        keycaps(c, x, y + 142.0, t);
    }
    if let Some(note) = note {
        let warn = theme::rgb(theme::WARNING);
        c.paragraph(x, y + 126.0, tw, &tr(note), 17.0, warn, Weight::Medium);
    } else if main.is_none() {
        let warn = theme::rgb(theme::WARNING);
        let text = tr("Not connected. Press any button on the remote.");
        c.paragraph(x, y + 126.0, tw, &text, 17.0, warn, Weight::Medium);
    }
    button_row(c, v, d, index, x, y + 282.0);
}

fn conflict_text(v: &ShellView, action: &Action, conflict: &Conflict) -> String {
    match conflict {
        Conflict::Taken(was) => tr("It does \"%1\" now and would stop doing that.")
            .replace("%1", &action_text(was, v.ctx, &tr)),
        Conflict::Duplicate(on) => tr("\"%1\" is on %2 already.")
            .replace("%1", &action_text(action, v.ctx, &tr))
            .replace("%2", &triggers_text(on, &tr)),
        Conflict::NoWayHome => {
            tr("No button would lead Home. Holding the Home button for a moment still does.")
        }
    }
}

fn confirm(
    c: &C,
    v: &ShellView,
    d: &WiiDialog,
    change: &WiiChange,
    action: &Action,
    trigger: Trigger,
    index: usize,
) {
    let w = 740.0;
    let mut notes: Vec<(String, bool)> = conflicts(&v.ctx.sys.wii.config, change, action, trigger)
        .iter()
        .map(|k| (conflict_text(v, action, k), true))
        .collect();
    if matches!(action, Action::Key(_) | Action::Pad(_)) {
        notes.push((
            tr("What it does in an app is up to the app: it has to take keys or game controllers."),
            false,
        ));
    }
    let x_off = match beside(trigger.buttons, None) {
        Extension::None => 212.0,
        Extension::Classic => 372.0,
        _ => 286.0,
    };
    let tw = w - x_off - 36.0;
    // As high as the notes turn out to be.
    let quiet = c.opacity(0.0);
    let heights: Vec<f32> = notes
        .iter()
        .map(|(t, _)| prose(&quiet, 0.0, 0.0, tw - 24.0, t, theme::text2()) + 12.0)
        .collect();
    let text_h: f32 = heights.iter().sum();
    let n = d.choices(v.ctx).len() as f32;
    let h = (92.0 + 52.0 + text_h + n * 62.0 + 24.0).max(420.0);
    let title = action_text(action, v.ctx, &tr);
    let (mx, y) = sheet(c, w, h, "remote", &title);
    let at = (mx + 62.0, y + 2.0);
    pictures(c, "wii-confirm", at, 286.0, trigger.buttons, None, None);
    let x = mx + x_off;
    keycaps(c, x, y + 14.0, trigger);
    let mut ty = y + 48.0;
    for ((text, warns), h) in notes.iter().zip(&heights) {
        let color = if *warns {
            theme::rgb(theme::WARNING)
        } else {
            theme::text3()
        };
        c.circle(x + 6.0, ty + 11.0, 4.0, color);
        prose(c, x + 24.0, ty, tw - 24.0, text, theme::text2());
        ty += h;
    }
    buttons(c, v, d, index, x, ty.max(y + 52.0), tw);
}

fn name(c: &C, copy: bool, osk: &catostv_core::osk::Osk) {
    let title = tr(if copy {
        "Name of the copy"
    } else {
        "Name of the profile"
    });
    let (mx, y) = sheet(c, 760.0, 470.0, "keyboard", &title);
    widgets::keyboard(
        c,
        osk,
        mx + 40.0,
        y - 8.0,
        680.0,
        &tr("Name"),
        true,
        "wii-name",
        &|r, col| Target::OverlayKey(r, col),
    );
}

#[cfg(test)]
mod tests;
