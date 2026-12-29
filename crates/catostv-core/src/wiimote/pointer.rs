//! From the remote's infrared camera to the hand on the screen.
//!
//! The camera in the front of the remote sees the sensor bar's two lights as
//! dots. Where they are says where the remote points:
//!
//! 1. **Dots → bar.** The pair of dots that looks most like the bar: level
//!    (the accelerometer knows which way is down), where it was a moment ago,
//!    and as wide. One dot is enough while the other is out of view.
//! 2. **Bar → aim.** The middle of the bar, turned back by how far the remote
//!    is rolled, so that right is right however it is held.
//! 3. **Aim → screen.** The part of the view that is the screen: from
//!    calibration, or a sensible guess from where the bar is.
//! 4. **Screen → hand.** Smoothing that follows quicker the further the hand
//!    is behind, then a small radius the aim can wander in without moving
//!    the hand at all.
//!
//! Without a sensor bar the hand can be moved with a stick or the D-pad
//! ([`Tracker::nudge`]) and, when the user turned it on, by turning the
//! remote (MotionPlus) or tilting it (accelerometer). That is a stand-in, not
//! the same thing: motion drifts, and cannot know where the screen is.
//!
//! Directions: x to the right, y **down**, roll clockwise as the user sees
//! it. Camera positions are shares of its width (1024) from the middle.
//! Screen positions run from 0 to 1.

use super::config::{Bar, Bounds, PointerSettings};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// The camera's resolution (what the kernel reports).
const CAM_W: f64 = 1024.0;
const CAM_H: f64 = 768.0;
/// The camera's horizontal field of view in degrees (Dolphin's measured
/// value). Only the motion fallback needs it, to turn as far as pointing
/// would.
const FOV_DEG: f64 = 42.0;

/// How much of the camera's width the screen takes without calibration: a
/// 50" TV from 2.5 m. The bar stays in view up to every corner.
const SCREEN_W: f64 = 0.56;
const SCREEN_H: f64 = SCREEN_W * 9.0 / 16.0;
/// How far the bar is beyond the edge of the screen (same units).
const BAR_GAP: f64 = 0.018;
/// The furthest from the middle of its view the camera can follow the bar
/// (across: one of its lights is enough).
const VIEW: P = (0.48, 0.355);

/// The hand stays this long after the last dot is gone (seconds): a hand in
/// front of the lights, a turn of the wrist.
pub const LOST_SECS: f64 = 0.25;
/// Pointing further beside the screen than this share of it is pointing
/// away. More without calibration: a TV close by is larger than the guess.
const MARGIN: f64 = 0.25;
const MARGIN_GUESS: f64 = 0.5;
/// No bar for this long: motion takes over, when it is allowed to.
const MOTION_AFTER: f64 = 1.0;
/// Pressing a button may move the aim this far (screen widths) for this
/// long (seconds) without moving the hand; then it lets go as slowly.
const GRIP: f64 = 0.015;
const GRIP_SECS: f64 = 0.25;
/// The camera's picture is never quite still: also with the remote on the
/// table its dots change between neighbouring pixels, and at the edge of the
/// screen one pixel turns the hand by five. When the lights of the bar have on
/// average stayed in an area of this size (pixels) for so many seconds, that
/// is no movement until one of them leaves it. Or the remote would be in use
/// for ever.
const FLICKER: f64 = 3.0;
const LIES_AFTER: f64 = 3.0;
/// The average is taken over about so many seconds.
const FLICKER_SECS: f64 = 0.25;
/// The next step when no new input comes (seconds). A little longer than the
/// remote's own rate (100 a second), so usually its input sets the pace.
const STEP: f64 = 0.012;

/// MotionPlus units per degree per second (8192 × 9 / 440, as the kernel
/// scales the slow range).
const GYRO_UNITS: f64 = 8192.0 * 9.0 / 440.0;

/// What moves the hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Infrared,
    /// MotionPlus: turning the remote.
    Gyro,
    /// Accelerometer: tilting it.
    Tilt,
    Stick,
}

impl Source {
    pub const ALL: [Source; 4] = [Self::Infrared, Self::Gyro, Self::Tilt, Self::Stick];

    pub fn name(self) -> &'static str {
        match self {
            Self::Infrared => "infrared",
            Self::Gyro => "gyro",
            Self::Tilt => "tilt",
            Self::Stick => "stick",
        }
    }
}

/// The hand: where on the screen (0..=1), how far it is turned (radians,
/// clockwise) and what moves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub roll: f64,
    pub source: Source,
}

/// Where the remote points, before the screen comes into it (for
/// calibration and the test page).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aim {
    pub x: f64,
    pub y: f64,
}

type P = (f64, f64);

fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn scale(a: P, k: f64) -> P {
    (a.0 * k, a.1 * k)
}
fn len(a: P) -> f64 {
    a.0.hypot(a.1)
}
fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
/// Turn what a remote rolled by `r` sees level again.
fn level(p: P, r: f64) -> P {
    let (s, c) = r.sin_cos();
    (c * p.0 - s * p.1, s * p.0 + c * p.1)
}
/// The shortest way from one angle to another, -π..=π.
fn turn(from: f64, to: f64) -> f64 {
    let d = (to - from).rem_euclid(TAU);
    if d > PI { d - TAU } else { d }
}

/// The camera's four dots as the kernel reports them: x to the right in the
/// picture, y upward, 1023 / 1023 for none.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Camera {
    raw: [[i32; 2]; 4],
}

impl Camera {
    /// An `ABS_HAT*` value of the IR device (`0x10` = first dot's x, `0x11`
    /// its y, and so on).
    pub fn set(&mut self, code: u16, value: i32) {
        if let 0x10..=0x17 = code {
            let i = usize::from(code - 0x10);
            self.raw[i / 2][i % 2] = value;
        }
    }

    /// The dots that are there, in the camera's own coordinates.
    pub fn dots(&self) -> impl Iterator<Item = (i32, i32)> {
        self.raw
            .into_iter()
            .map(|[x, y]| (x, y))
            // 0/0 is a device that has not reported yet.
            .filter(|&(x, y)| (0..1024).contains(&x) && (0..768).contains(&y) && (x, y) != (0, 0))
    }

    /// The dots as the hand moves: pointing right moves them right, pointing
    /// up moves them up (y down), from the middle of the picture.
    fn seen(&self) -> Vec<P> {
        self.dots()
            .map(|(x, y)| {
                (
                    (CAM_W - 1.0) / 2.0 - f64::from(x),
                    f64::from(y) - (CAM_H - 1.0) / 2.0,
                )
            })
            .collect()
    }
}

/// One light of the bar, to tell the camera's flicker from a movement.
#[derive(Debug, Clone, Copy)]
struct Light {
    at: P,
    /// When it was seen there; nothing while it is out of view.
    seen: Option<f64>,
    /// Where it is on average, and the area that has been in since then.
    mean: P,
    area: (P, P),
    since: f64,
}

impl Light {
    fn new(at: P, now: f64) -> Self {
        Self {
            at,
            seen: Some(now),
            mean: at,
            area: (at, at),
            since: now,
        }
    }

    fn goes_to(&mut self, at: P, now: f64) {
        self.stays(now);
        self.at = at;
        self.seen = Some(now);
        // Nobody waits for the average when it goes far.
        if len(sub(at, self.mean)) > 1.5 * FLICKER {
            self.since = now;
        }
    }

    /// Out of view. If it comes back where it was, it has not moved.
    fn goes_out(&mut self, now: f64) {
        self.stays(now);
        self.seen = None;
    }

    /// Only changes are reported: until now it was where it was.
    fn stays(&mut self, now: f64) {
        let Some(seen) = self.seen else { return };
        let k = 1.0 - (-(now - seen) / FLICKER_SECS).exp();
        let mean = add(self.mean, scale(sub(self.at, self.mean), k));
        let (from, to) = self.area;
        self.mean = mean;
        self.area = (
            (from.0.min(mean.0), from.1.min(mean.1)),
            (to.0.max(mean.0), to.1.max(mean.1)),
        );
        if len(sub(self.area.1, self.area.0)) > FLICKER {
            self.area = (mean, mean);
            self.since = seen;
        }
    }

    /// It has been in the same place for a while.
    fn rests(&self, now: f64) -> bool {
        now - self.since >= LIES_AFTER
    }
}

/// The sensor bar as last seen.
#[derive(Debug, Clone, Copy)]
struct Seen {
    /// Its two lights, in pointing direction order.
    ends: [P; 2],
    /// Those that are in view (one that could be either is the first).
    lights: [Option<P>; 2],
    roll: f64,
    at: f64,
    /// When both ends were in view; one of them may have left it since. Never:
    /// it is a single light, a lamp perhaps.
    both_at: f64,
    /// There was no other light.
    alone: bool,
}

/// One end of the bar is known to be that for so long without the other.
const SURE_SECS: f64 = 60.0;

impl Seen {
    /// Both ends were seen (not worked out from one).
    fn both(&self) -> bool {
        self.both_at == self.at
    }

    /// It is the bar.
    fn sure(&self) -> bool {
        self.at - self.both_at < SURE_SECS
    }

    fn centre(&self) -> P {
        scale(add(self.ends[0], self.ends[1]), 0.5)
    }
    fn width(&self) -> f64 {
        len(sub(self.ends[1], self.ends[0]))
    }
}

/// Follows a value: slowly when it is close, at once when it is far away.
#[derive(Debug, Clone, Copy)]
struct Follow {
    /// Cut-off frequency at no distance (Hz).
    slow: f64,
    /// Distance at which it follows at full speed.
    reach: f64,
}

/// Cut-off frequency at full speed (Hz).
const FAST: f64 = 25.0;

impl Follow {
    /// The share of the way to go in `dt` seconds.
    fn share(self, distance: f64, dt: f64) -> f64 {
        let near = (distance / self.reach).min(1.0);
        let cutoff = self.slow + (FAST - self.slow).max(0.0) * near;
        1.0 - (-TAU * cutoff * dt.clamp(0.0, 0.1)).exp()
    }
}

/// Which way is down.
#[derive(Debug, Default, Clone, Copy)]
struct Gravity {
    v: Option<[f64; 3]>,
    at: f64,
}

impl Gravity {
    /// New accelerometer values (raw counts; one g is about 100). Movement
    /// is not gravity: samples far from one g count little.
    fn feed(&mut self, raw: [f64; 3], now: f64) {
        let g = raw.iter().map(|a| a * a).sum::<f64>().sqrt();
        if !(20.0..400.0).contains(&g) {
            return;
        }
        let Some(v) = &mut self.v else {
            self.v = Some(raw);
            self.at = now;
            return;
        };
        let steady = (len3(*v) - g).abs() < 25.0;
        let tau = if steady { 0.08 } else { 0.6 };
        let k = 1.0 - (-(now - self.at).clamp(0.0, 0.1) / tau).exp();
        self.at = now;
        for (v, r) in v.iter_mut().zip(raw) {
            *v += (r - *v) * k;
        }
    }

    /// How far the remote is rolled; `None` while it points straight up or
    /// down, where rolling it changes nothing for gravity.
    fn roll(&self) -> Option<f64> {
        let v = self.v?;
        (v[0].hypot(v[2]) > 0.35 * len3(v)).then(|| v[0].atan2(v[2]))
    }

    /// How far it points up.
    fn pitch(&self) -> Option<f64> {
        let v = self.v?;
        Some((-v[1]).atan2(v[0].hypot(v[2])))
    }
}

fn len3(v: [f64; 3]) -> f64 {
    v.iter().map(|a| a * a).sum::<f64>().sqrt()
}

/// MotionPlus: turning rates, with the sensor's own drift taken out.
#[derive(Debug, Default, Clone)]
struct Gyro {
    /// Yaw, roll, pitch at rest, in degrees a second.
    zero: Option<[f64; 3]>,
    quiet: Option<Quiet>,
    last: Option<f64>,
}

/// A stretch of readings that hardly differ.
#[derive(Debug, Clone, Copy)]
struct Quiet {
    since: f64,
    sum: [f64; 3],
    count: f64,
    low: [f64; 3],
    high: [f64; 3],
}

impl Gyro {
    /// Rest this long to learn the zero point (seconds).
    const REST: f64 = 0.5;
    /// Rates that vary less than this are rest (degrees a second).
    const QUIET: f64 = 2.5;

    /// Rates in degrees a second since the last sample, and how long that
    /// was. Nothing until the remote was held still once.
    fn feed(&mut self, raw: [f64; 3], now: f64) -> Option<([f64; 3], f64)> {
        let rate = raw.map(|r| r / GYRO_UNITS);
        let mut q = self.quiet.take().unwrap_or(Quiet {
            since: now,
            sum: [0.0; 3],
            count: 0.0,
            low: rate,
            high: rate,
        });
        for (i, r) in rate.into_iter().enumerate() {
            q.sum[i] += r;
            q.low[i] = q.low[i].min(r);
            q.high[i] = q.high[i].max(r);
        }
        q.count += 1.0;
        if (0..3).all(|i| q.high[i] - q.low[i] < Self::QUIET) {
            if now - q.since >= Self::REST {
                self.zero = Some(q.sum.map(|s| s / q.count));
            } else {
                self.quiet = Some(q);
            }
        }
        let dt = self.last.map_or(0.0, |l| (now - l).clamp(0.0, 0.05));
        self.last = Some(now);
        let zero = self.zero?;
        Some((std::array::from_fn(|i| rate[i] - zero[i]), dt))
    }
}

/// Turns one remote's sensors into one hand.
#[derive(Debug, Clone)]
pub struct Tracker {
    settings: PointerSettings,
    /// Screen width divided by its height.
    aspect: f64,

    camera: Camera,
    /// Its last complete report, and whether roll and aim are still on their
    /// way to what it shows.
    picture: Camera,
    settling: bool,
    bar: Option<Seen>,
    /// The bar is in view right now, or a light that may be one end of it.
    tracked: bool,
    /// Such a light was a lamp: something else moves the hand
    /// ([`Self::give_way`]).
    lamp: bool,
    lost_at: f64,
    /// The lights of the bar, also while they are out of view.
    lights: [Option<Light>; 2],
    /// They were at rest when the last one went out.
    lies: bool,
    gravity: Gravity,
    /// What the accelerometer's roll is off by, learned from the bar.
    roll_error: f64,
    gyro: Gyro,
    /// When the MotionPlus last reported.
    gyro_at: Option<f64>,

    /// How wide the bar was when both ends were last in view.
    width: f64,

    /// Roll of the hand, smoothed.
    roll: f64,
    roll_at: Option<f64>,
    /// Steadied aim and when it was last updated, for calibration.
    aim: Option<(P, f64)>,

    /// Where the hand should be.
    target: P,
    source: Source,
    /// What is left of a jump that is being hidden.
    blend: P,
    /// Smoothed, and what the hand shows.
    smooth: P,
    hand: P,
    /// Hand speed (screen widths a second), to loosen the still radius.
    speed: f64,
    stepped_at: f64,
    /// Since when the aim is too far beside the screen.
    away_since: Option<f64>,
    shown: bool,
    /// Moves the screen under the aim ([`Self::recenter`]).
    offset: P,
    /// A button went down: hold the hand steady ([`Self::grip`]).
    grip: Option<f64>,
    /// Roll and pitch when tilting last moved the hand.
    tilt: Option<P>,
}

impl Tracker {
    pub fn new(settings: &PointerSettings, aspect: f64) -> Self {
        Self {
            settings: settings.clone(),
            aspect,
            camera: Camera::default(),
            picture: Camera::default(),
            settling: false,
            bar: None,
            tracked: false,
            lamp: false,
            lost_at: f64::NEG_INFINITY,
            lights: [None; 2],
            lies: false,
            gravity: Gravity::default(),
            roll_error: 0.0,
            gyro: Gyro::default(),
            gyro_at: None,
            width: 0.0,
            roll: 0.0,
            roll_at: None,
            aim: None,
            target: (0.5, 0.5),
            source: Source::Infrared,
            blend: (0.0, 0.0),
            smooth: (0.5, 0.5),
            hand: (0.5, 0.5),
            speed: 0.0,
            stepped_at: 0.0,
            away_since: None,
            shown: false,
            offset: (0.0, 0.0),
            grip: None,
            tilt: None,
        }
    }

    /// Settings or the screen's shape changed. Where the pointer was moved
    /// to by hand is kept unless the screen itself was set up anew.
    pub fn configure(&mut self, settings: &PointerSettings, aspect: f64) {
        if self.settings.bar != settings.bar || self.settings.bounds != settings.bounds {
            self.offset = (0.0, 0.0);
        }
        self.settings = settings.clone();
        self.aspect = aspect;
        if self.tracked {
            self.aim_at_screen();
        } else {
            self.forget_lights();
        }
    }

    // -------------------------------------------------------- input

    /// One value of the IR device; [`Self::camera_frame`] ends a report.
    pub fn camera_axis(&mut self, code: u16, value: i32) {
        self.camera.set(code, value);
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    /// The camera's report is complete.
    pub fn camera_frame(&mut self, now: f64) {
        self.picture = self.camera;
        self.look(now);
    }

    /// Work out where the remote points. The kernel only reports what has
    /// changed: no report is the same picture again.
    fn look(&mut self, now: f64) {
        self.settling = false;
        let dots = self.picture.seen();
        let Some(bar) = self.find_bar(&dots, now) else {
            for light in self.lights.iter_mut().flatten() {
                light.goes_out(now);
            }
            if self.tracked {
                self.tracked = false;
                self.lost_at = now;
                self.lies = self.at_rest(now);
            }
            return;
        };
        let guessing = self.tracked && self.bar.is_some_and(|b| b.both() != bar.both());
        self.bar = Some(bar);
        for (light, seen) in self.lights.iter_mut().zip(bar.lights) {
            match (light, seen) {
                (Some(light), Some(at)) => light.goes_to(at, now),
                (Some(light), None) => light.goes_out(now),
                (light, seen) => *light = seen.map(|at| Light::new(at, now)),
            }
        }
        if self.at_rest(now) {
            // So is the hand, also when they were out of view meanwhile.
            self.tracked = true;
            return;
        }
        self.steer_roll(bar.roll, now);
        let c = level(bar.centre(), self.roll);
        let aim = (c.0 / CAM_W, c.1 / CAM_W);
        // Calibration wants a steady reading; the hand has its own filter.
        let steady = match self.aim {
            Some((a, at)) if self.tracked => {
                let k = 1.0 - (-(now - at) / 0.06).exp();
                add(a, scale(sub(aim, a), k))
            }
            _ => aim,
        };
        self.aim = Some((steady, now));
        self.settling = turn(self.roll, bar.roll).abs() > 0.002 || len(sub(aim, steady)) > 0.0002;
        let before = self.target;
        let came_back = !self.tracked;
        let was = self.source;
        self.tracked = true;
        self.source = Source::Infrared;
        self.target = self.on_screen(aim);
        if !self.shown {
            // It was not on the screen: it appears where the remote points.
            self.land();
        } else if guessing || (came_back && was != Source::Infrared) {
            self.blend = add(self.blend, sub(before, self.target));
        }
    }

    /// Accelerometer (raw counts: +x left, +y back, +z up).
    pub fn accel(&mut self, raw: [i32; 3], now: f64) {
        self.gravity.feed(raw.map(f64::from), now);
        if let Some(r) = self.gravity.roll()
            && !self.tracked
        {
            self.steer_roll(r + self.roll_error, now);
        }
        self.move_by_tilt(now);
    }

    /// MotionPlus (raw: yaw left, roll left, pitch down are positive).
    pub fn gyro(&mut self, raw: [i32; 3], now: f64) {
        self.gyro_at = Some(now);
        let Some((rate, dt)) = self.gyro.feed(raw.map(f64::from), now) else {
            return;
        };
        if !self.by_motion(now) {
            return;
        }
        // What the hand holds is turned against the room by the roll.
        let (right, up) = (-rate[0], -rate[2]);
        let (s, c) = self.roll.sin_cos();
        let v = (right * c + up * s, right * s - up * c);
        let dead = 0.5 + f64::from(self.settings.dead_zone) / 100.0 * 4.0;
        let speed = len(v);
        if speed <= dead {
            return;
        }
        let v = scale(v, (speed - dead) / speed);
        let faster = 1.0 + f64::from(self.settings.acceleration) / 100.0 * (speed / 90.0).min(1.5);
        // As far as pointing would move it.
        let (w, h) = self.screen().size();
        let far = dt * faster * self.gain() / FOV_DEG;
        self.relative(v.0 * far / w, v.1 * far / h, Source::Gyro);
    }

    /// The MotionPlus or an extension was unplugged.
    pub fn gyro_gone(&mut self) {
        self.gyro = Gyro::default();
        self.gyro_at = None;
    }

    /// All the lights that were seen have been in their places for a while.
    fn at_rest(&self, now: f64) -> bool {
        self.lights.iter().flatten().all(|l| l.rests(now))
    }

    /// Something else says where the hand is: when the lights are back, that
    /// has to be worked out, even if they have not moved.
    fn forget_lights(&mut self) {
        self.lights = [None; 2];
        self.lies = false;
    }

    /// The camera was switched off or the remote is gone.
    pub fn camera_gone(&mut self, now: f64) {
        self.camera = Camera::default();
        self.aim = None;
        self.forget_lights();
        if self.tracked {
            self.tracked = false;
            self.lost_at = now;
        }
    }

    /// Move the hand by a share of the screen (stick, D-pad). Does nothing
    /// while the sensor bar says where it is.
    pub fn nudge(&mut self, dx: f64, dy: f64) {
        self.give_way();
        if !self.tracked {
            self.relative(dx, dy, Source::Stick);
        }
    }

    /// The hand is moved without the bar. A single light that nobody knows to
    /// be one end of it doesn't hold it back: it is a lamp, until both ends
    /// are in view or the hand is put away.
    fn give_way(&mut self) {
        if self.tracked && !self.sees_bar() {
            self.lamp = true;
            self.tracked = false;
        }
    }

    // ------------------------------------------------------- the bar

    /// The sensor bar among the dots.
    fn find_bar(&mut self, dots: &[P], now: f64) -> Option<Seen> {
        let down = self.gravity.roll().map(|r| r + self.roll_error);
        let recent = self.bar.filter(|b| self.tracked || now - b.at < 3.0);
        let expected = down.or(recent.map(|b| b.roll)).unwrap_or(0.0);

        let mut best: Option<(f64, Seen)> = None;
        for (i, &a) in dots.iter().enumerate() {
            for &b in &dots[i + 1..] {
                let d = sub(b, a);
                let width = len(d);
                if width < 8.0 {
                    continue;
                }
                // The line gives the roll but not which end is up.
                let line = (-d.1).atan2(d.0);
                let (roll, ends) = if turn(expected, line).abs() <= FRAC_PI_2 {
                    (line, [a, b])
                } else {
                    (line + PI, [b, a])
                };
                let slant = turn(expected, roll).abs();
                if slant > 0.7 && down.is_some() {
                    continue; // 40° off level: a lamp, not the bar
                }
                let seen = Seen {
                    ends,
                    lights: ends.map(Some),
                    roll,
                    at: now,
                    both_at: now,
                    alone: dots.len() == 2,
                };
                // Level, and as wide as a bar a few steps away looks (its
                // own lights close by, or a lamp across the room, are not).
                let mut cost = slant / 0.35 + 0.5 * (width / 130.0).ln().abs();
                if let Some(b) = recent {
                    cost += len(sub(seen.centre(), b.centre())) / 100.0
                        + (width / b.width().max(8.0)).ln().abs();
                }
                // Of the bar and its reflection in a shiny shelf, the upper.
                cost -= level(seen.centre(), roll).1 / 500.0;
                if best.is_none_or(|(c, _)| cost < c) {
                    best = Some((cost, seen));
                }
            }
        }
        if let Some((_, seen)) = best {
            self.lamp = false;
            self.width = seen.width();
            if let Some(r) = self.gravity.roll() {
                // Accelerometers are a few degrees off; the bar is level.
                let error = turn(r, seen.roll);
                if error.abs() < 0.4 {
                    self.roll_error += turn(self.roll_error, error) * 0.02;
                }
            }
            return Some(seen);
        }
        if self.lamp {
            return None;
        }
        self.one_light(dots, recent, expected, now)
    }

    /// Only one end is in view: the other is where it has to be.
    fn one_light(&self, dots: &[P], recent: Option<Seen>, roll: f64, now: f64) -> Option<Seen> {
        // From the first end to the second, as the remote is held now
        // (nothing when both were never seen: the dot is the best guess).
        let along = level((self.width, 0.0), -roll);
        let near = recent.and_then(|bar| {
            dots.iter()
                .flat_map(|&d| [0, 1].map(|end| (d, end, len(sub(d, bar.ends[end])))))
                .min_by(|a, b| a.2.total_cmp(&b.2))
                .filter(|(_, _, far)| *far < 0.45 * self.width.max(60.0))
        });
        let (dot, end) = match near {
            Some((dot, end, _)) => (dot, Some(end)),
            None => {
                // Not where either end was: the other one must be outside
                // the picture.
                let dot = *dots.first()?;
                let outside = |p: P| p.0.abs() > CAM_W / 2.0 || p.1.abs() > CAM_H / 2.0;
                let end = match (outside(add(dot, along)), outside(sub(dot, along))) {
                    (true, false) => Some(0),
                    (false, true) => Some(1),
                    _ => None,
                };
                (dot, end)
            }
        };
        let ends = match end {
            Some(0) => [dot, add(dot, along)],
            Some(_) => [sub(dot, along), dot],
            None => {
                let half = scale(along, 0.5);
                [sub(dot, half), add(dot, half)]
            }
        };
        // It goes on from the bar: where one end was, or with nothing else it
        // could be.
        let known = recent.filter(|b| near.is_some() || self.tracked && b.alone);
        Some(Seen {
            ends,
            lights: match end {
                Some(1) => [None, Some(dot)],
                _ => [Some(dot), None],
            },
            roll,
            at: now,
            both_at: known.map_or(f64::NEG_INFINITY, |b| b.both_at),
            alone: dots.len() == 1,
        })
    }

    /// Follow the remote's roll: calm while it is held still (the bar is
    /// small in the picture, so its angle is noisy), quick when it turns.
    fn steer_roll(&mut self, to: f64, now: f64) {
        let d = turn(self.roll, to);
        let k = self.roll_at.map_or(1.0, |at| {
            Follow {
                slow: 1.5,
                reach: 0.25,
            }
            .share(d.abs(), now - at)
        });
        self.roll = turn(0.0, self.roll + d * k);
        self.roll_at = Some(now);
    }

    // ---------------------------------------------------- the screen

    /// The part of the camera's view that is the screen.
    fn screen(&self) -> Bounds {
        self.settings.bounds.unwrap_or_else(|| {
            let y = SCREEN_H / 2.0 + BAR_GAP;
            // The bar above the middle of the screen is lower than the aim.
            let y = match self.settings.bar {
                Bar::Above => y,
                Bar::Below => -y,
            };
            let (w, h) = (SCREEN_W / 2.0, SCREEN_H / 2.0);
            Bounds::upright(-w, y - h, w, y + h)
        })
    }

    /// 50 = as it is, 100 = twice as far for the same movement.
    fn gain(&self) -> f64 {
        2f64.powf((f64::from(self.settings.sensitivity) - 50.0) / 50.0)
    }

    /// The place for an aim, as the user has set it up. The sides of the
    /// screen are at 0 and 1, but it goes on beyond them.
    fn place(&self, aim: P) -> P {
        let from_middle = sub(self.screen().place(aim), (0.5, 0.5));
        add(
            add(scale(from_middle, self.gain()), (0.5, 0.5)),
            self.offset,
        )
    }

    fn on_screen(&self, aim: P) -> P {
        let (x, y) = self.place(aim);
        // Straight across and straight up, as far as the camera follows.
        let across = |x: f64| self.place((x, aim.1)).0;
        let up = |y: f64| self.place((aim.0, y)).1;
        let centred = self.offset != (0.0, 0.0);
        let mut x = stretch(x, across(-VIEW.0), across(VIEW.0), centred);
        let mut y = stretch(y, up(-VIEW.1), up(VIEW.1), centred);
        if self.settings.invert_x {
            x = 1.0 - x;
        }
        if self.settings.invert_y {
            y = 1.0 - y;
        }
        (x, y)
    }

    fn aim_at_screen(&mut self) {
        if let Some(b) = self.bar {
            let c = level(b.centre(), self.roll);
            self.target = self.on_screen((c.0 / CAM_W, c.1 / CAM_W));
        }
    }

    /// Where the remote points now is the middle of the screen from now on
    /// (until the bar or the calibration changes, or the remote is gone).
    pub fn recenter(&mut self) {
        if self.tracked
            && let Some(b) = self.bar
        {
            let c = level(b.centre(), self.roll);
            let here = self.place((c.0 / CAM_W, c.1 / CAM_W));
            self.offset = add(self.offset, sub((0.5, 0.5), here));
        } else {
            self.forget_lights();
        }
        self.target = (0.5, 0.5);
        self.tilt = None;
        self.land();
    }

    /// Show the hand without a sensor bar, in the middle, for
    /// [`Self::nudge`] to move.
    pub fn appear(&mut self) {
        if self.shown {
            return;
        }
        self.give_way();
        if !self.tracked {
            self.source = Source::Stick;
            self.target = (0.5, 0.5);
            self.forget_lights();
            self.land();
        }
    }

    /// Take a hand that was moved with [`Self::nudge`] off the screen until
    /// it is moved again.
    pub fn put_away(&mut self) {
        self.lamp = false;
        if self.source == Source::Stick {
            self.source = Source::Infrared;
            self.shown = false;
        }
    }

    /// A button goes down: a press must land where the hand was, however
    /// hard it is pressed.
    pub fn grip(&mut self, now: f64) {
        self.grip = Some(now);
    }

    /// Put the hand on its target at once.
    fn land(&mut self) {
        self.blend = (0.0, 0.0);
        self.smooth = inside(self.target);
        self.hand = self.smooth;
        self.speed = 0.0;
    }

    // -------------------------------------------- without the bar

    /// Motion moves the hand now: allowed, and the bar has been gone for a
    /// while.
    fn by_motion(&self, now: f64) -> bool {
        self.settings.motion && !self.tracked && now - self.lost_at > MOTION_AFTER
    }

    fn move_by_tilt(&mut self, now: f64) {
        let turning = self.gyro_at.is_some_and(|t| now - t < 1.0) && self.gyro.zero.is_some();
        if !self.by_motion(now) || turning {
            self.tilt = None;
            return;
        }
        let (Some(roll), Some(pitch)) = (self.gravity.roll(), self.gravity.pitch()) else {
            return;
        };
        let Some(from) = self.tilt else {
            self.tilt = Some((roll, pitch));
            return;
        };
        let d = (turn(from.0, roll), pitch - from.1);
        // One step of the accelerometer is half a degree: wait for more
        // than noise.
        let dead = (0.3 + f64::from(self.settings.dead_zone) / 100.0 * 2.0).to_radians();
        if len(d) < dead {
            return;
        }
        let k = self.gain();
        // Slip along behind the movement, so it does not come in steps.
        let part = scale(d, (len(d) - dead) / len(d));
        self.tilt = Some(add(from, part));
        self.relative(
            part.0.to_degrees() / 60.0 * k,
            -part.1.to_degrees() / 40.0 * k,
            Source::Tilt,
        );
    }

    fn relative(&mut self, dx: f64, dy: f64, source: Source) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        let (dx, dy) = match source {
            // Inverting is about where the remote points.
            Source::Stick => (dx, dy),
            _ => (
                if self.settings.invert_x { -dx } else { dx },
                if self.settings.invert_y { -dy } else { dy },
            ),
        };
        if self.source == Source::Infrared {
            // Go on from what is on the screen, not from beside it.
            self.target = self.hand;
            self.blend = (0.0, 0.0);
        }
        self.source = source;
        self.target = inside(add(self.target, (dx, dy)));
        self.forget_lights();
    }

    // -------------------------------------------------------- output

    /// Move the hand on to `now`; `None` while it is not on the screen.
    pub fn tick(&mut self, now: f64) -> Option<Pose> {
        if self.tracked && self.bar.is_some_and(|b| b.at < now) {
            self.look(now);
        }
        let dt = (now - self.stepped_at).max(0.0);
        self.stepped_at = now;
        self.shown = self.on_the_screen(now);
        if !self.shown {
            self.speed = 0.0;
            return None;
        }
        self.blend = scale(self.blend, (-dt / 0.07).exp());
        if self.across(self.blend) < 1e-4 {
            self.blend = (0.0, 0.0);
        }
        let to = inside(add(self.target, self.blend));
        let d = sub(to, self.smooth);
        let s = f64::from(self.settings.smoothing) / 100.0;
        let k = Follow {
            slow: 5.0 * (-3.0 * s).exp(),
            reach: 0.02 + 0.1 * s,
        }
        .share(self.across(d), dt);
        let step = scale(d, k);
        self.smooth = add(self.smooth, step);
        if self.across(sub(to, self.smooth)) < 5e-5 {
            self.smooth = to;
        }
        if dt > 0.0 {
            let v = self.across(step) / dt;
            self.speed += (v - self.speed) * (1.0 - (-dt / 0.05).exp());
        }
        // The hand hangs on the aim by a short thread: slack, it rests. The
        // faster it goes, the shorter the thread.
        let mut slack = f64::from(self.settings.jitter) / 100.0 * 0.01 / (1.0 + self.speed * 6.0);
        // Pressing a button nudges the remote: until it is over, only a
        // real movement counts.
        if let Some(since) = self.grip {
            let over = (now - since - GRIP_SECS) / GRIP_SECS;
            if over < 1.0 {
                slack = slack.max(GRIP * (1.0 - over.max(0.0)));
            } else {
                self.grip = None;
            }
        }
        let pull = sub(self.smooth, self.hand);
        let far = self.across(pull);
        // The edges can always be reached.
        let edge = |v: f64| v <= 0.0 || v >= 1.0;
        if far > slack || edge(self.smooth.0) || edge(self.smooth.1) {
            let share = if far > slack && far > 0.0 {
                (far - slack) / far
            } else {
                0.0
            };
            self.hand = add(self.hand, scale(pull, share));
            for (h, s) in [
                (&mut self.hand.0, self.smooth.0),
                (&mut self.hand.1, self.smooth.1),
            ] {
                if edge(s) {
                    *h = s;
                }
            }
        }
        Some(self.pose())
    }

    fn pose(&self) -> Pose {
        Pose {
            x: self.hand.0,
            y: self.hand.1,
            roll: self.roll,
            source: self.source,
        }
    }

    /// A distance on the screen, as a share of its width.
    fn across(&self, d: P) -> f64 {
        d.0.hypot(d.1 / self.aspect)
    }

    fn on_the_screen(&mut self, now: f64) -> bool {
        let away_since = self.away_since.take();
        match self.source {
            Source::Infrared => {
                let margin = match self.settings.bounds {
                    Some(_) => MARGIN,
                    None => MARGIN_GUESS,
                };
                // A fast hand is at the edge long before the remote points
                // there.
                let far = (0.5 + margin) * self.gain().max(1.0);
                let beside = |v: f64| (v - 0.5).abs() > far;
                if self.tracked && (beside(self.target.0) || beside(self.target.1)) {
                    let since = away_since.unwrap_or(now);
                    self.away_since = Some(since);
                    return self.shown && now - since < LOST_SECS;
                }
                self.tracked || (self.shown && now - self.lost_at < LOST_SECS)
            }
            Source::Gyro | Source::Tilt => self.settings.motion,
            Source::Stick => true,
        }
    }

    /// When [`Self::tick`] is needed next without new input: while the hand
    /// is on its way, or about to disappear.
    pub fn next_deadline(&self) -> Option<f64> {
        if !self.shown {
            return None;
        }
        let leaving = !self.tracked && self.source == Source::Infrared
            || self.away_since.is_some()
            || self.grip.is_some();
        let moving = self.smooth != inside(add(self.target, self.blend)) || self.speed > 0.01;
        // A light on its own is taken for the bar only for a while.
        let alone = self.bar.filter(|b| self.tracked && !b.both() && b.sure());
        (leaving || moving || self.settling)
            .then_some(self.stepped_at + STEP)
            .or(alone.map(|b| b.both_at + SURE_SECS + 0.01))
    }

    /// Dots in view (0 to 4) and whether the bar was found among them.
    pub fn signal(&self) -> (usize, bool) {
        (self.camera.dots().count(), self.tracked)
    }

    /// The remote lay still when it lost sight of the bar.
    pub fn lies(&self) -> bool {
        self.lies
    }

    /// The bar is in view: both ends, or one that both were seen with. Any
    /// other light may be a lamp.
    pub fn sees_bar(&self) -> bool {
        self.tracked && self.bar.is_some_and(|b| b.sure())
    }

    /// Where the remote points, steadied, for calibration.
    pub fn aim(&self) -> Option<Aim> {
        self.aim
            .filter(|_| self.tracked)
            .map(|((x, y), _)| Aim { x, y })
    }

    pub fn roll(&self) -> f64 {
        self.roll
    }

    /// Where the hand is, whether it is shown or not.
    pub fn at(&self) -> (f64, f64) {
        self.hand
    }

    pub fn shown(&self) -> bool {
        self.shown
    }
}

fn inside(p: P) -> P {
    (p.0.clamp(0.0, 1.0), p.1.clamp(0.0, 1.0))
}

/// Between places on the screen and where the remote aims. The corners say
/// it all: what is between them is spread evenly.
impl Bounds {
    /// Where the remote aims for a place on the screen.
    fn aim(&self, (x, y): P) -> P {
        let [tl, tr, br, bl] = self.corners;
        let between = |a: P, b: P, k: f64| add(scale(a, 1.0 - k), scale(b, k));
        between(between(tl, tr, x), between(bl, br, x), y)
    }

    /// The place on the screen for an aim, or beside it.
    fn place(&self, aim: P) -> P {
        // aim = tl + x·e + y·f + x·y·g: a quadratic equation for y, then x.
        // Upright (g = 0) it is a linear one, which this form allows.
        let [tl, tr, br, bl] = self.corners;
        let (e, f) = (sub(tr, tl), sub(bl, tl));
        let g = sub(sub(br, bl), e);
        let h = sub(aim, tl);
        // Positive for every screen and as far as the camera sees.
        let b = (cross(e, f) + cross(h, g)).max(1e-9);
        let c = cross(h, e);
        let y = -2.0 * c / (b + (b * b - 4.0 * cross(g, f) * c).max(0.0).sqrt());
        let along = add(e, scale(g, y));
        let x = dot(sub(h, scale(f, y)), along) / dot(along, along).max(1e-9);
        (x, y)
    }

    /// Width and height, in the middle.
    fn size(&self) -> P {
        let [tl, tr, br, bl] = self.corners;
        (
            (tr.0 - tl.0 + br.0 - bl.0) / 2.0,
            (bl.1 - tl.1 + br.1 - tr.1) / 2.0,
        )
    }
}

/// Where on the screen the calibration targets are, clockwise from the top
/// left. They keep away from the edge opposite the bar, where the camera
/// would lose the bar on a large TV close by.
pub fn targets(bar: Bar) -> [(f64, f64); 4] {
    let (top, bottom) = match bar {
        Bar::Above => (0.1, 0.55),
        Bar::Below => (0.45, 0.9),
    };
    [(0.2, top), (0.8, top), (0.8, bottom), (0.2, bottom)]
}

/// The screen, from aiming at the [`targets`]. `None` when that cannot be a
/// screen (the same spot twice, two targets swapped).
///
/// Two targets would do for someone right in front of the TV. From the side
/// the bar looks tilted, more so the further away from it the remote points,
/// and only all four corners show that.
pub fn calibrate(bar: Bar, aims: [Aim; 4]) -> Option<Bounds> {
    let [from, _, to, _] = targets(bar);
    let between = Bounds {
        corners: aims.map(|a| (a.x, a.y)),
    };
    // From the targets on to the corners.
    Bounds::new(Bounds::upright(0.0, 0.0, 1.0, 1.0).corners.map(|corner| {
        let (dx, dy) = sub(corner, from);
        between.aim((dx / (to.0 - from.0), dy / (to.1 - from.1)))
    }))
}

/// Along one side of the screen (0..=1): exactly where the remote points,
/// except when the camera would lose the bar before an edge is reached
/// (`first` and `last`: how far it can follow; a large TV close by). Then
/// the hand runs ahead over the last stretch, so that every edge can be
/// reached. The middle stays where it is when the user has set it.
fn stretch(y: f64, first: f64, last: f64, centred: bool) -> f64 {
    const STRETCH: f64 = 0.35;
    const SHORTEST: f64 = 0.1;
    let halves = centred || first > 0.0 && last < 1.0;
    let ahead = |y: f64, last: f64| {
        let mut from = last - STRETCH;
        if halves {
            from = from.max(0.5f64.min(last - SHORTEST));
        }
        let runs = last < 1.0 && last > STRETCH && y > from;
        runs.then_some(from + (y - from) * (1.0 - from) / (last - from))
    };
    ahead(y, last)
        .or_else(|| Some(1.0 - ahead(1.0 - y, 1.0 - first)?))
        .unwrap_or(y)
}

#[cfg(test)]
mod tests {
    use super::super::sim::{Remote, Room};
    use super::*;

    const DT: f64 = 0.01;

    /// A tracker, the room it is in and the clock.
    struct Rig {
        t: Tracker,
        room: Room,
        r: Remote,
        now: f64,
    }

    impl Rig {
        fn new(settings: PointerSettings) -> Self {
            let room = Room {
                bar: settings.bar,
                ..Room::default()
            };
            Self {
                t: Tracker::new(&settings, 16.0 / 9.0),
                room,
                r: Remote::default(),
                now: 1.0,
            }
        }

        /// One report of the remote (100 a second).
        fn report(&mut self) -> Option<Pose> {
            self.now += DT;
            self.t.accel(self.r.accel(), self.now);
            let dots = self.r.dots(&self.room);
            let before = self.t.camera;
            for (i, (x, y)) in dots.into_iter().enumerate() {
                let code = 0x10 + 2 * i as u16;
                self.t.camera_axis(code, x);
                self.t.camera_axis(code + 1, y);
            }
            // The kernel only tells what has changed.
            let news = self.t.camera != before;
            if news {
                self.t.camera_frame(self.now);
            }
            // And nothing else happens before it is due.
            let due = self.t.next_deadline().is_some_and(|t| t <= self.now);
            if news || due || self.t.by_motion(self.now) {
                self.t.tick(self.now);
            }
            self.t.shown.then(|| self.t.pose())
        }

        fn hold(&mut self, secs: f64) -> Option<Pose> {
            let mut p = None;
            for _ in 0..(secs / DT).round() as usize {
                p = self.report();
            }
            p
        }

        /// Point at a place on the screen and wait until the hand is there.
        fn point(&mut self, x: f64, y: f64) -> Pose {
            self.r.aim_at(&self.room, x, y);
            self.hold(0.6).expect("the hand is on the screen")
        }

        /// Set up like the calibration page does.
        fn calibrate(&mut self) {
            let mut s = self.t.settings.clone();
            let aims = targets(s.bar).map(|(x, y)| {
                self.r.aim_at(&self.room, x, y);
                self.hold(0.6);
                self.t.aim().expect("the bar is in view")
            });
            s.bounds = Some(calibrate(s.bar, aims).expect("a screen"));
            self.t.configure(&s, 16.0 / 9.0);
        }
    }

    fn settings(bar: Bar) -> PointerSettings {
        PointerSettings {
            bar,
            ..PointerSettings::default()
        }
    }

    #[test]
    fn the_hand_goes_where_the_remote_goes_however_it_is_held() {
        for bar in [Bar::Above, Bar::Below] {
            for roll in (-180..180).step_by(15) {
                let mut rig = Rig::new(settings(bar));
                rig.r.roll = f64::from(roll).to_radians();
                let mid = rig.point(0.5, 0.5);
                let right = rig.point(0.7, 0.5);
                let down = rig.point(0.5, 0.7);
                let note = format!("bar {bar:?}, rolled {roll}: {mid:?} {right:?} {down:?}");
                assert!(right.x > mid.x + 0.1, "{note}");
                assert!((right.y - mid.y).abs() < 0.04, "{note}");
                assert!(down.y > mid.y + 0.1, "{note}");
                assert!((down.x - mid.x).abs() < 0.04, "{note}");
                assert!(turn(mid.roll, rig.r.roll).abs() < 0.05, "{note}");
            }
        }
    }

    #[test]
    fn without_calibration_the_middle_is_about_the_middle() {
        for bar in [Bar::Above, Bar::Below] {
            let mut rig = Rig::new(settings(bar));
            let p = rig.point(0.5, 0.5);
            assert!((p.x - 0.5).abs() < 0.03 && (p.y - 0.5).abs() < 0.1, "{p:?}");
            // And every corner can be reached.
            for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                rig.r
                    .aim_at(&rig.room, (x - 0.5) * 1.1 + 0.5, (y - 0.5) * 1.1 + 0.5);
                let p = rig.hold(0.8).unwrap();
                assert!(
                    (p.x - x).abs() < 0.02 && (p.y - y).abs() < 0.02,
                    "{bar:?} {p:?}"
                );
            }
        }
    }

    #[test]
    fn calibrated_the_hand_is_where_the_remote_points() {
        for (bar, seat, roll) in [
            (Bar::Below, [0.0, 0.0, 2.5], 0.0),
            (Bar::Above, [0.0, 0.1, 2.6], 0.35),
            (Bar::Below, [0.5, -0.1, 3.5], -0.8),
            (Bar::Above, [-0.4, 0.2, 2.8], PI),
        ] {
            let mut rig = Rig::new(settings(bar));
            rig.r.at = seat;
            rig.r.roll = roll;
            rig.calibrate();
            for (x, y) in [
                (0.1, 0.1),
                (0.5, 0.5),
                (0.9, 0.2),
                (0.25, 0.8),
                (0.95, 0.95),
            ] {
                let p = rig.point(x, y);
                // 3 cm on a 50" TV, across the room and with the
                // remote turned in the hand.
                assert!(
                    (p.x - x).abs() < 0.03 && (p.y - y).abs() < 0.05,
                    "{bar:?} from {seat:?}: {x} {y} -> {p:?}"
                );
            }
        }
    }

    #[test]
    fn it_can_be_calibrated_from_every_seat() {
        let (mut seats, mut compared) = (0, 0);
        for bar in [Bar::Above, Bar::Below] {
            for x in [-1.4f64, -0.7, -0.3, 0.0, 0.5, 1.0] {
                for y in [-0.3, 0.0, 0.3] {
                    for z in [1.5, 2.0, 2.7, 4.5] {
                        if x.abs() > 0.7 * z {
                            continue; // more than 35° to the side
                        }
                        let mut rig = Rig::new(settings(bar));
                        rig.r.at = [x, y, z];
                        // Nobody holds it quite level.
                        rig.r.roll = 0.17 * x.signum();
                        rig.calibrate();
                        seats += 1;
                        let points = [0.1, 0.5, 0.9].map(|y| [0.1, 0.5, 0.9].map(|x| (x, y)));
                        for (px, py) in points.into_iter().flatten() {
                            rig.r.aim_at(&rig.room, px, py);
                            let p = rig.hold(0.6);
                            // Too far for the camera, or on the last
                            // stretch before that: there the hand runs
                            // ahead, which another test is about.
                            let runs = rig.t.aim().is_none_or(|a| {
                                let a = (a.x, a.y);
                                len(sub(rig.t.place(a), rig.t.on_screen(a))) > 0.001
                            });
                            if rig.t.signal() != (2, true) || runs {
                                continue;
                            }
                            compared += 1;
                            let p = p.unwrap();
                            // A finger's width on a 50" TV, two in the
                            // corners seen from far to the side.
                            let ok = if x.abs() < 0.36 * z { 0.045 } else { 0.07 };
                            let off = (p.x - px).hypot((p.y - py) * 9.0 / 16.0) * 16.0 / 9.0;
                            assert!(off < ok, "{bar:?} {:?}: {px} {py} {p:?}", rig.r.at);
                        }
                    }
                }
            }
        }
        assert!(seats > 120 && compared > 900, "{seats} {compared}");
    }

    #[test]
    fn close_to_a_large_tv_every_edge_can_still_be_reached() {
        for bar in [Bar::Above, Bar::Below] {
            let mut rig = Rig::new(settings(bar));
            rig.r.at = [0.0, 0.0, 1.6];
            rig.calibrate();
            // On the bar's side the hand is where the remote points.
            let y = if bar == Bar::Above { 0.2 } else { 0.8 };
            let p = rig.point(0.5, y);
            assert!((p.x - 0.5).abs() < 0.03 && (p.y - y).abs() < 0.03, "{p:?}");
            // As far as the camera still sees the bar.
            let far = 370.0 / 1333.8 * 1.6;
            let y = match bar {
                Bar::Above => 0.5 + (far - rig.room.bar_y()) / rig.room.screen.1,
                Bar::Below => 0.5 - (far + rig.room.bar_y()) / rig.room.screen.1,
            };
            rig.r.aim_at(&rig.room, 0.5, y);
            let p = rig.hold(0.6).unwrap();
            let edge = if bar == Bar::Above { 1.0 } else { 0.0 };
            assert_eq!(p.y, edge, "{bar:?}: aiming at {y}");
        }
    }

    #[test]
    fn a_still_remote_leaves_the_hand_still() {
        let mut rig = Rig::new(PointerSettings::default());
        rig.r.noise = 1;
        rig.point(0.4, 0.6);
        let was = rig.report().unwrap();
        for _ in 0..1000 {
            let p = rig.report().unwrap();
            assert_eq!((p.x, p.y), (was.x, was.y));
        }
        // Without noise the kernel stops reporting; so does the tracker.
        rig.r.noise = 0;
        rig.hold(1.0);
        assert_eq!(rig.t.next_deadline(), None);
        assert!(rig.t.tick(rig.now + 60.0).is_some(), "no news is no loss");
    }

    /// The picture of a real camera never is: the dots sit between pixels.
    #[test]
    fn a_flickering_picture_lets_the_hand_rest() {
        // (Far from the middle one pixel is most of a percent of the screen.)
        for (i, (x, y)) in [(0.5, 0.5), (0.15, 0.3), (0.85, 0.25), (0.2, 0.8)]
            .into_iter()
            .enumerate()
        {
            // The last never saw more than one light.
            for (covered, always) in [
                (None, false),
                (Some(0), false),
                (Some(1), false),
                (Some(0), true),
            ] {
                // Also without the filter: that is about a hand that trembles.
                for (jitter, flicker, noise) in [(30, 40, 0), (0, 40, 0), (0, 0, 2)] {
                    let new = || {
                        let mut rig = Rig::new(PointerSettings {
                            jitter,
                            ..PointerSettings::default()
                        });
                        rig.r.at = [0.2 * i as f64 - 0.3, 0.0, 2.2 + 0.2 * i as f64];
                        rig.r.roll = 0.15 * i as f64 - 0.2;
                        rig.room.covered = covered.filter(|_| always);
                        rig.point(x, y);
                        rig.room.covered = covered;
                        rig
                    };
                    let to = x + 0.2 * (0.5 - x).signum();
                    let part = |i| x + (to - x) * f64::from(i) / 20.0;

                    let mut rig = new();
                    (rig.r.flicker, rig.r.noise) = (flicker, noise);
                    rig.hold(LIES_AFTER + 1.0);
                    let lights = if covered.is_some() { 1 } else { 2 };
                    assert_eq!(rig.t.signal(), (lights, true));
                    let was = rig.report().unwrap();
                    for _ in 0..3000 {
                        let p = rig.report().unwrap();
                        assert_eq!((p.x, p.y), (was.x, was.y), "{x} {y} {covered:?} {jitter}");
                    }
                    // Somebody stands in front of one light.
                    if covered.is_none() {
                        rig.room.covered = Some(i % 2);
                        for _ in 0..300 {
                            let p = rig.report().unwrap();
                            assert_eq!((p.x, p.y), (was.x, was.y), "{i}");
                        }
                        rig.room.covered = None;
                    }
                    // Or walks past.
                    rig.room.off = true;
                    assert_eq!(rig.hold(2.0), None);
                    rig.room.off = false;
                    let p = rig.hold(0.5).expect("the hand is back");
                    assert!((p.x - was.x).hypot(p.y - was.y) < 0.02, "{was:?} {p:?}");
                    rig.hold(LIES_AFTER + 1.0);
                    let was = rig.report().unwrap();
                    // A real movement counts at once, and arrives where that
                    // of a remote that never lay there does.
                    (rig.r.flicker, rig.r.noise) = (0, 0);
                    let mut other = new();
                    for i in 1..=20 {
                        rig.r.aim_at(&rig.room, part(i), y);
                        other.r.aim_at(&other.room, part(i), y);
                        let (p, q) = (rig.report().unwrap(), other.report().unwrap());
                        let behind = (q.x - p.x) * (to - x).signum();
                        assert!(behind < 0.02, "{i}: {was:?} {p:?} {q:?}");
                    }
                    let (p, q) = (rig.hold(0.6).unwrap(), other.hold(0.6).unwrap());
                    assert!((p.x - q.x).hypot(p.y - q.y) < 0.01, "{p:?} {q:?}");
                }
            }
        }
    }

    /// The remote stops, and so do its reports. Calibration needs to know
    /// where, also when the hand has long been at the edge of a screen that is
    /// only a guess yet.
    #[test]
    fn the_aim_arrives_without_more_reports() {
        for (from, x, y) in [(0.2, 0.8, 0.6), (0.7, 0.2, 0.9), (0.99, 1.15, 0.5)] {
            let mut rig = Rig::new(PointerSettings {
                smoothing: 0,
                ..PointerSettings::default()
            });
            rig.point(from, 0.5);
            rig.point(x, y);
            let aim = rig.t.aim().expect("the bar is in view");
            let c = level(rig.t.bar.unwrap().centre(), rig.t.roll);
            let off = len(sub((aim.x, aim.y), scale(c, 1.0 / CAM_W)));
            assert!(off < 0.0003, "{off}");
            assert_eq!(rig.t.next_deadline(), None);
        }
    }

    #[test]
    fn one_odd_picture_is_no_movement() {
        let at = (100.0, 50.0);
        let mut light = Light::new(at, 0.0);
        for i in 2..10 {
            // The next report puts it right; in between there is none.
            let now = 2.0 * f64::from(i);
            for (there, now) in [((104.0, 50.0), now), (at, now + DT)] {
                light.goes_to(there, now);
                assert!(light.rests(now), "{light:?}");
            }
        }
        light.goes_to((105.0, 50.0), 30.0);
        assert!(!light.rests(30.0));
        // Where it stays it rests again.
        for i in 1..=(LIES_AFTER / DT) as u32 + 50 {
            light.goes_to((105.0, 50.0), 30.0 + f64::from(i) * DT);
        }
        assert!(light.rests(30.5 + LIES_AFTER), "{light:?}");
        // One that is out of view doesn't move either, whatever was seen of
        // it last; but it can be back somewhere else.
        for i in 40..60 {
            light.goes_to((103.0 + f64::from(i % 5), 50.0), f64::from(i));
            light.goes_out(f64::from(i) + DT);
            assert!(light.rests(f64::from(i) + 0.5), "{light:?}");
        }
        light.goes_to((112.0, 50.0), 60.0);
        assert!(!light.rests(60.0));
        // It lay there from the time it got there, although nothing was
        // reported any more.
        light.goes_to((130.0, 50.0), 70.0);
        light.goes_out(80.0);
        light.goes_to((130.0, 50.0), 81.0);
        assert!(light.rests(81.0), "{light:?}");
        assert!(!light.rests(72.0));
    }

    /// What moved the hand while the bar was out of view has no say when it
    /// is back, however still the remote lay before.
    #[test]
    fn after_a_rest_the_bar_says_where_the_hand_is() {
        type Happens = fn(&mut Rig);
        let meanwhile: [(&str, Happens); 6] = [
            ("nothing", |_| {}),
            ("a stick", |r| r.t.nudge(0.2, 0.1)),
            ("a press", |r| r.t.appear()),
            ("the middle", |r| r.t.recenter()),
            ("the camera was off", |r| r.t.camera_gone(r.now)),
            ("other settings", |r| {
                r.t.settings.sensitivity = 80;
                r.t.configure(&r.t.settings.clone(), 16.0 / 9.0);
            }),
        ];
        for (what, happens) in meanwhile {
            let mut rig = Rig::new(PointerSettings::default());
            rig.point(0.4, 0.6);
            rig.hold(10.0);
            rig.room.off = true;
            rig.hold(1.0);
            happens(&mut rig);
            rig.hold(0.1);
            rig.room.off = false;
            let p = rig.hold(1.0).expect("a hand");
            assert!(rig.t.aim().is_some(), "{what}");
            // Like one that has seen nothing of all this.
            let mut fresh = Rig::new(rig.t.settings.clone());
            fresh.room.bar = rig.room.bar;
            let q = fresh.point(0.4, 0.6);
            assert!((p.x - q.x).hypot(p.y - q.y) < 0.002, "{what}: {p:?} {q:?}");
        }
    }

    /// A slow movement is one, too: it is left behind by two pixels at most.
    #[test]
    fn a_remote_that_lay_still_is_followed_slowly_too() {
        let mut rig = Rig::new(PointerSettings {
            jitter: 0,
            ..PointerSettings::default()
        });
        rig.point(0.5, 0.5);
        rig.hold(10.0);
        let from = rig.r.yaw;
        for _ in 0..1000 {
            // Two degrees in ten seconds.
            rig.r.yaw += 0.035 / 1000.0;
            let p = rig.report().unwrap();
            let there = (rig.r.yaw - from) * CAM_W / 2.0 / 21f64.to_radians().tan() / CAM_W;
            let behind = 0.5 + there / SCREEN_W - p.x;
            assert!(behind.abs() < 0.008, "{behind}");
        }
    }

    /// Whoever holds it is never that quiet.
    #[test]
    fn a_calm_hand_is_followed_all_the_time() {
        let mut rig = Rig::new(PointerSettings::default());
        rig.point(0.4, 0.4);
        let (yaw, pitch) = (rig.r.yaw, rig.r.pitch);
        let mut last = rig.report().unwrap();
        let (mut quiet, mut longest) = (0, 0);
        for i in 0..6000 {
            let t = f64::from(i) * DT;
            // A tenth of a degree, slowly, and the trembling on top of it.
            rig.r.yaw = yaw + 0.0017 * (t * 1.9).sin() + 0.0004 * (t * 50.0).sin();
            rig.r.pitch = pitch + 0.0017 * (t * 1.3).cos() + 0.0004 * (t * 57.0).cos();
            let p = rig.report().unwrap();
            let lies = rig.t.lights.iter().flatten().all(|l| l.rests(rig.now));
            assert!(t < 1.0 || !lies, "{t}: {:?}", rig.t.lights);
            quiet = if (p.x, p.y) == (last.x, last.y) {
                quiet + 1
            } else {
                0
            };
            longest = longest.max(quiet);
            last = p;
        }
        assert!(f64::from(longest) * DT < 2.0, "{longest}");
    }

    #[test]
    fn pressing_a_button_does_not_move_the_hand() {
        let mut rig = Rig::new(PointerSettings::default());
        let at = rig.point(0.5, 0.5);
        rig.t.grip(rig.now);
        // The press tips the remote by a third of a degree and back.
        for i in 0..20 {
            rig.r.pitch += if i < 10 { -0.0006 } else { 0.0006 };
            let p = rig.report().unwrap();
            assert_eq!((p.x, p.y), (at.x, at.y));
        }
        // A real movement still counts at once.
        rig.t.grip(rig.now);
        rig.r.aim_at(&rig.room, 0.6, 0.5);
        assert!(rig.hold(0.1).unwrap().x > at.x + 0.06);
        // And it all ends by itself.
        rig.hold(1.0);
        assert!(rig.t.grip.is_none());
        assert_eq!(rig.t.next_deadline(), None);
    }

    #[test]
    fn it_is_quick_and_does_not_overshoot() {
        let mut rig = Rig::new(PointerSettings::default());
        let from = rig.point(0.2, 0.5).x;
        rig.r.aim_at(&rig.room, 0.8, 0.5);
        let mut last = from;
        let mut took = None;
        for i in 1..=60 {
            let x = rig.report().unwrap().x;
            assert!(x + 1e-9 >= last, "went back");
            last = x;
            if took.is_none() && x > from + 0.95 * (rig.t.target.0 - from) {
                took = Some(f64::from(i) * DT);
            }
        }
        assert!(took.unwrap() <= 0.08, "{took:?}");
        assert!(last <= rig.t.target.0 + 1e-9);
    }

    #[test]
    fn one_light_is_enough() {
        let mut rig = Rig::new(settings(Bar::Below));
        rig.r.roll = 0.3;
        let both = rig.point(0.45, 0.5);
        for covered in [0, 1] {
            rig.room.covered = Some(covered);
            for _ in 0..100 {
                let p = rig.report().unwrap();
                assert!(
                    (p.x - both.x).abs() < 0.01 && (p.y - both.y).abs() < 0.015,
                    "light {covered}: {both:?} {p:?}"
                );
            }
            rig.room.covered = None;
            rig.hold(0.5);
        }
    }

    #[test]
    fn sweeping_past_the_edge_of_the_view_has_no_jumps() {
        // Close to the TV the bar leaves the camera's view one light at a
        // time.
        let mut rig = Rig::new(PointerSettings {
            smoothing: 0,
            jitter: 0,
            ..settings(Bar::Below)
        });
        rig.r.at = [0.0, 0.0, 1.2];
        for turn in [1.0, -1.0] {
            rig.r.yaw = 0.0;
            rig.r.pitch = -0.1;
            rig.hold(0.5);
            let mut last = rig.t.target.0;
            let mut lights = [false; 3];
            while rig.t.tracked {
                rig.r.yaw += turn * 0.004;
                rig.report();
                let x = rig.t.target.0;
                if rig.t.tracked {
                    assert!((x - last).abs() < 0.05, "{last} -> {x} at {}", rig.r.yaw);
                    last = x;
                }
                lights[rig.t.signal().0] = true;
            }
            assert_eq!(lights, [true; 3]);
        }
    }

    #[test]
    fn lamps_and_reflections_are_not_the_bar() {
        for bar in [Bar::Above, Bar::Below] {
            let mut rig = Rig::new(settings(bar));
            let clean = rig.point(0.55, 0.45);
            let bar_y = rig.room.bar_y();
            for others in [
                // The bar mirrored in the shelf below it.
                vec![[-0.1, bar_y - 0.12, 0.05], [0.1, bar_y - 0.12, 0.05]],
                // A lamp beside the TV, and a candle on the shelf.
                vec![[0.75, bar_y + 0.35, 0.0]],
                vec![[-0.35, bar_y - 0.1, 0.1]],
            ] {
                let mut rig = Rig::new(settings(bar));
                rig.room.others = others;
                let p = rig.point(0.55, 0.45);
                assert!(
                    (p.x - clean.x).abs() < 0.01 && (p.y - clean.y).abs() < 0.01,
                    "{bar:?} {:?}: {clean:?} {p:?}",
                    rig.room.others
                );
            }
        }
    }

    #[test]
    fn it_disappears_when_the_bar_does_and_comes_back_in_the_right_place() {
        let mut rig = Rig::new(PointerSettings::default());
        let at = rig.point(0.3, 0.3);
        rig.room.off = true;
        rig.report();
        let lost = rig.now;
        // Still there for a moment, where it was.
        let p = rig.t.tick(lost + 0.2).unwrap();
        assert!((p.x - at.x).abs() < 0.001 && (p.y - at.y).abs() < 0.001);
        assert!(rig.t.next_deadline().is_some());
        assert_eq!(rig.t.tick(lost + LOST_SECS + 0.01), None);
        assert_eq!(rig.t.next_deadline(), None);
        assert_eq!(rig.t.aim(), None);
        assert_eq!(rig.t.signal(), (0, false));
        rig.now = lost + 5.0;
        rig.room.off = false;
        rig.r.aim_at(&rig.room, 0.8, 0.7);
        let first = rig.report().unwrap();
        let settled = rig.hold(0.5).unwrap();
        assert!(
            (first.x - settled.x).abs() < 0.03 && (first.y - settled.y).abs() < 0.03,
            "it must not glide in from the old place: {first:?} {settled:?}"
        );
    }

    #[test]
    fn a_blink_of_the_bar_is_not_seen() {
        let mut rig = Rig::new(PointerSettings::default());
        let at = rig.point(0.3, 0.3);
        rig.room.off = true;
        for _ in 0..20 {
            assert!(rig.report().is_some());
        }
        rig.room.off = false;
        let p = rig.report().unwrap();
        assert!((p.x - at.x).abs() < 0.005 && (p.y - at.y).abs() < 0.005);
    }

    #[test]
    fn pointing_far_beside_the_screen_is_pointing_away() {
        // A TV far away: the camera still sees the bar well beside it.
        let mut rig = Rig::new(PointerSettings::default());
        rig.r.at = [0.0, 0.0, 4.5];
        rig.calibrate();
        // Just beside it the hand waits at the edge.
        rig.r.aim_at(&rig.room, 1.1, 0.5);
        assert_eq!(rig.hold(1.0).unwrap().x, 1.0);
        // Further out it goes, but not for a slip.
        rig.r.aim_at(&rig.room, 1.6, 0.5);
        assert!(rig.hold(LOST_SECS - 0.05).is_some());
        assert_eq!(rig.hold(1.0), None);
        assert_eq!(rig.t.signal(), (2, true));
        assert!((rig.point(0.5, 0.5).x - 0.5).abs() < 0.03);
        // However fast the hand is, or slow.
        for sensitivity in [0, 25, 75, 100] {
            let bounds = rig.t.settings.bounds;
            let settings = PointerSettings {
                sensitivity,
                bounds,
                ..PointerSettings::default()
            };
            let mut rig = Rig::new(settings);
            rig.r.at = [0.0, 0.0, 4.5];
            for x in [0.02, 0.1, 0.9, 0.98] {
                rig.r.aim_at(&rig.room, x, 0.5);
                assert!(rig.hold(1.0).is_some(), "{sensitivity}: {x}");
            }
            rig.r.aim_at(&rig.room, 1.6, 0.5);
            // The slowest needs all the way to the edge.
            assert_eq!(rig.hold(1.0).is_some(), sensitivity == 0);
        }
    }

    #[test]
    fn settings_do_what_they_say() {
        let travel = |s: PointerSettings| {
            let mut rig = Rig::new(s);
            let a = rig.point(0.45, 0.45);
            let b = rig.point(0.55, 0.55);
            (b.x - a.x, b.y - a.y)
        };
        let plain = travel(PointerSettings::default());
        let fast = travel(PointerSettings {
            sensitivity: 100,
            ..PointerSettings::default()
        });
        assert!((fast.0 / plain.0 - 2.0).abs() < 0.15, "{fast:?} {plain:?}");
        let slow = travel(PointerSettings {
            sensitivity: 0,
            ..PointerSettings::default()
        });
        assert!((plain.0 / slow.0 - 2.0).abs() < 0.25, "{slow:?} {plain:?}");
        let flipped = travel(PointerSettings {
            invert_x: true,
            ..PointerSettings::default()
        });
        assert!(flipped.0 < -0.05 && flipped.1 > 0.05, "{flipped:?}");
        let flipped = travel(PointerSettings {
            invert_y: true,
            ..PointerSettings::default()
        });
        assert!(flipped.0 > 0.05 && flipped.1 < -0.05, "{flipped:?}");
    }

    #[test]
    fn recentring_makes_this_the_middle() {
        let mut rig = Rig::new(PointerSettings::default());
        rig.point(0.7, 0.3);
        rig.t.recenter();
        let p = rig.t.tick(rig.now).unwrap();
        assert_eq!((p.x, p.y), (0.5, 0.5));
        let p = rig.hold(0.3).unwrap();
        assert!(
            (p.x - 0.5).abs() < 0.01 && (p.y - 0.5).abs() < 0.01,
            "{p:?}"
        );
        assert!(rig.point(0.8, 0.3).x > 0.55);
        // Moving the bar starts over.
        rig.t.configure(&settings(Bar::Above), 16.0 / 9.0);
        assert_eq!(rig.t.offset, (0.0, 0.0));
        // Close to a large TV too, where the camera loses the bar before
        // the edge.
        for bar in [Bar::Above, Bar::Below] {
            for (inches, z) in [(43.0, 1.5), (55.0, 1.8), (65.0, 2.0), (75.0, 2.4)] {
                let mut rig = Rig::new(settings(bar));
                rig.room.screen = (inches * 0.022_14, inches * 0.012_45);
                rig.r.at = [0.0, 0.0, z];
                rig.point(0.5, 0.5);
                rig.t.recenter();
                let p = rig.hold(0.6).unwrap();
                assert!(
                    (p.x - 0.5).abs() < 0.01 && (p.y - 0.5).abs() < 0.01,
                    "{bar:?} {inches}: {p:?}"
                );
            }
        }
    }

    #[test]
    fn corners_make_a_screen_or_nothing() {
        let c = |aims: [(f64, f64); 4]| calibrate(Bar::Above, aims.map(|(x, y)| Aim { x, y }));
        // Targets from 0.2 to 0.8 across, from 0.1 to 0.55 down.
        let seen = [(-0.15, 0.1), (0.15, 0.1), (0.15, 0.19), (-0.15, 0.19)];
        assert_eq!(c(seen), Some(Bounds::upright(-0.25, 0.08, 0.25, 0.28)));
        // In the wrong order, or without having moved.
        for (a, b) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
            let mut swapped = seen;
            swapped.swap(a, b);
            assert_eq!(c(swapped), None, "{a} for {b}");
            let mut twice = seen;
            twice[b] = twice[a];
            assert_eq!(c(twice), None, "{a} twice");
        }
        assert_eq!(c([seen[0]; 4]), None);
    }

    #[test]
    fn a_leaning_screen_is_undone() {
        for b in [
            Bounds::upright(-0.28, -0.35, 0.28, -0.03),
            Bounds {
                corners: [(-0.3, -0.32), (0.25, -0.38), (0.3, -0.02), (-0.2, -0.04)],
            },
            Bounds {
                corners: [(-0.2, 0.1), (0.2, 0.0), (0.32, 0.2), (-0.34, 0.35)],
            },
        ] {
            assert!(Bounds::new(b.corners).is_some());
            for x in [-0.5, 0.0, 0.25, 0.5, 1.0, 1.4] {
                for y in [-0.3, 0.0, 0.5, 0.75, 1.0, 1.3] {
                    let (px, py) = b.place(b.aim((x, y)));
                    assert!(
                        (px - x).abs() < 1e-9 && (py - y).abs() < 1e-9,
                        "{b:?}: {x} {y} -> {px} {py}"
                    );
                }
            }
        }
        // Whatever comes in, a number comes out.
        let b = Bounds {
            corners: [(0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)],
        };
        let (x, y) = b.place((0.3, -0.2));
        assert!(x.is_finite() && y.is_finite());
    }

    // ------------------------------------------------ without the bar

    /// Turn at a steady rate (degrees a second) for a while.
    fn spin(rig: &mut Rig, yaw: f64, pitch: f64, secs: f64) -> Option<Pose> {
        let mut p = None;
        for _ in 0..(secs / DT).round() as usize {
            rig.r.yaw += (yaw * DT).to_radians();
            rig.r.pitch += (pitch * DT).to_radians();
            rig.now += DT;
            let g = rig.r.gyro(yaw, pitch);
            rig.t.accel(rig.r.accel(), rig.now);
            rig.t.gyro(g, rig.now);
            p = rig.t.tick(rig.now);
        }
        p
    }

    fn motion() -> PointerSettings {
        PointerSettings {
            motion: true,
            dead_zone: 0,
            acceleration: 0,
            ..PointerSettings::default()
        }
    }

    #[test]
    fn turning_moves_the_hand_without_a_bar_when_allowed() {
        for roll in [0.0, 0.5, FRAC_PI_2, PI, -2.0] {
            let mut rig = Rig::new(motion());
            rig.r.roll = roll;
            rig.r.gyro_zero = [3.0, -2.0, 1.0];
            assert_eq!(spin(&mut rig, 0.0, 0.0, 1.0), None, "at rest nothing shows");
            // 5 degrees to the right, a fifth of the screen.
            let p = spin(&mut rig, 25.0, 0.0, 0.2).unwrap();
            assert_eq!(p.source, Source::Gyro);
            assert!((rig.t.target.0 - 0.5 - 5.0 / 25.2).abs() < 0.02, "{p:?}");
            assert!((rig.t.target.1 - 0.5).abs() < 0.03, "{roll}: {p:?}");
            let y = rig.t.target.1;
            spin(&mut rig, 0.0, 20.0, 0.1);
            assert!(rig.t.target.1 < y - 0.08, "up is up");
            // At rest it stays: the sensor's drift is known.
            let was = rig.t.target;
            spin(&mut rig, 0.0, 0.0, 5.0);
            assert!(len(sub(rig.t.target, was)) < 0.01);
        }
    }

    #[test]
    fn motion_is_off_unless_the_user_wants_it() {
        let mut rig = Rig::new(PointerSettings::default());
        spin(&mut rig, 0.0, 0.0, 1.0);
        assert_eq!(spin(&mut rig, 40.0, 0.0, 0.5), None);
        rig.r.roll = 0.6;
        assert_eq!(spin(&mut rig, 0.0, 0.0, 0.5), None);
    }

    #[test]
    fn tilting_moves_the_hand_without_motionplus() {
        let mut rig = Rig::new(motion());
        rig.room.off = true;
        rig.hold(1.5);
        rig.r.roll = 0.3;
        let p = rig.hold(0.6).unwrap();
        assert_eq!(p.source, Source::Tilt);
        assert!(p.x > 0.7 && (p.y - 0.5).abs() < 0.05, "{p:?}");
        rig.r.roll = 0.0;
        rig.r.pitch = 0.2;
        let p = rig.hold(0.6).unwrap();
        assert!((p.x - 0.5).abs() < 0.05 && p.y < 0.3, "{p:?}");
    }

    #[test]
    fn the_bar_takes_over_from_a_stick_without_a_jump() {
        let mut rig = Rig::new(PointerSettings::default());
        rig.t.nudge(0.2, 0.1);
        rig.now += DT;
        let p = rig.t.tick(rig.now).unwrap();
        assert_eq!(p.source, Source::Stick);
        rig.r.aim_at(&rig.room, 0.4, 0.5);
        let mut last = p.x;
        for _ in 0..60 {
            let p = rig.report().unwrap();
            assert!((p.x - last).abs() < 0.08, "{last} -> {}", p.x);
            last = p.x;
        }
        assert!((last - rig.t.target.0).abs() < 0.01);
        // While the bar is in view the stick does not argue with it.
        rig.t.nudge(0.3, 0.0);
        assert_eq!(rig.t.source, Source::Infrared);
    }

    #[test]
    fn rubbish_in_never_gives_rubbish_out() {
        let mut t = Tracker::new(&motion(), 16.0 / 9.0);
        let mut seed = 1u32;
        let mut rnd = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % n
        };
        let mut now = 0.0;
        for _ in 0..20_000 {
            now += f64::from(rnd(40)) / 1000.0;
            match rnd(8) {
                0 => t.accel(std::array::from_fn(|_| rnd(1000) as i32 - 500), now),
                1 => t.gyro(std::array::from_fn(|_| rnd(32_000) as i32 - 16_000), now),
                2 => t.camera_frame(now),
                3 => t.nudge(f64::from(rnd(100)) / 50.0 - 1.0, 0.1),
                4 if rnd(50) == 0 => t.recenter(),
                _ => t.camera_axis(0x10 + rnd(8) as u16, rnd(1100) as i32 - 20),
            }
            if let Some(p) = t.tick(now) {
                assert!((0.0..=1.0).contains(&p.x) && (0.0..=1.0).contains(&p.y));
                assert!(p.roll.is_finite());
            }
        }
    }

    #[test]
    fn the_last_stretch_has_no_gap_and_never_turns_back() {
        // (The last four: much larger than the view.)
        let screens = [
            (-0.05, 0.42),
            (-0.42, 0.05),
            (-0.17, 0.17),
            (0.0, 0.6),
            (-0.45, 0.4),
            (-0.6, 0.6),
            (-0.02, 0.9),
            (-0.9, 0.02),
        ];
        for ((from, to), centred) in screens.into_iter().flat_map(|s| [(s, false), (s, true)]) {
            let mut last = f64::NEG_INFINITY;
            let at = |v: f64| (v - from) / (to - from);
            let place = |v: f64| stretch(at(v), at(-VIEW.1), at(VIEW.1), centred);
            for i in -400..=400 {
                let p = place(f64::from(i) / 1000.0);
                assert!(p > last, "{from}..{to} at {i}");
                assert!(last.is_infinite() || p - last < 0.02, "{from}..{to} at {i}");
                last = p;
            }
            // Both edges are inside the view.
            assert!(place(-VIEW.1) < 1e-9);
            assert!(place(VIEW.1) > 1.0 - 1e-9);
        }
        // Everything in view: exactly where the remote points.
        assert_eq!(stretch(1.0 / 3.0, -0.2, 1.1, false), 1.0 / 3.0);
    }
}
