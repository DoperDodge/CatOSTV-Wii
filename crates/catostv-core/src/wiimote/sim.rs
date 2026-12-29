//! A remote in a living room, for tests: where its camera sees the sensor
//! bar and what its motion sensors report, from its position and direction.
//!
//! The camera and sensor directions are the ones Dolphin's emulated remote
//! uses (`WiimoteEmu/Camera.cpp`, `Dynamics.cpp`), worked out here again
//! with plain vectors so that nothing of the code under test is reused.

use super::config::Bar;

type V = [f64; 3];

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn mix(a: V, s: f64, b: V, t: f64) -> V {
    std::array::from_fn(|i| a[i] * s + b[i] * t)
}

/// The TV stands at the origin: x to the right, y up, z towards the sofa
/// (metres).
pub struct Room {
    /// Size of the picture (a 50" TV).
    pub screen: (f64, f64),
    pub bar: Bar,
    /// Lamps and reflections.
    pub others: Vec<V>,
    /// One of the bar's lights is covered.
    pub covered: Option<usize>,
    /// The bar has no power.
    pub off: bool,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            screen: (1.107, 0.623),
            bar: Bar::Below,
            others: Vec::new(),
            covered: None,
            off: false,
        }
    }
}

impl Room {
    pub fn bar_y(&self) -> f64 {
        match self.bar {
            Bar::Above => self.screen.1 / 2.0 + 0.03,
            Bar::Below => -self.screen.1 / 2.0 - 0.03,
        }
    }
}

/// Angles in radians; right, up and clockwise (as the user sees it) are
/// positive.
pub struct Remote {
    pub at: V,
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    /// Every dot is off by up to this many pixels.
    pub noise: i32,
    /// Every dot sits between two pixels and is seen in one of them and then
    /// in the other, for so many reports on average (0: never).
    pub flicker: u32,
    flips: std::cell::Cell<u32>,
    /// MotionPlus at rest: yaw, roll, pitch in degrees a second.
    pub gyro_zero: V,
    seed: std::cell::Cell<u32>,
}

impl Default for Remote {
    fn default() -> Self {
        Self {
            at: [0.0, 0.0, 2.5],
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            noise: 0,
            flicker: 0,
            flips: std::cell::Cell::new(0),
            gyro_zero: [0.0; 3],
            seed: std::cell::Cell::new(42),
        }
    }
}

impl Remote {
    /// The remote's right, up and forward in the room.
    fn axes(&self) -> (V, V, V) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let (sr, cr) = self.roll.sin_cos();
        let forward = [sy * cp, sp, -cy * cp];
        let right = [cy, 0.0, sy];
        let up = [-sy * sp, cp, cy * sp];
        // Rolled clockwise, the right side goes down.
        (mix(right, cr, up, -sr), mix(up, cr, right, sr), forward)
    }

    /// Turn it so that it points at this place of the picture (0..=1).
    pub fn aim_at(&mut self, room: &Room, x: f64, y: f64) {
        let to = [
            (x - 0.5) * room.screen.0 - self.at[0],
            (0.5 - y) * room.screen.1 - self.at[1],
            -self.at[2],
        ];
        self.yaw = to[0].atan2(-to[2]);
        self.pitch = to[1].atan2(to[0].hypot(to[2]));
    }

    /// Where the camera sees a light, in the kernel's coordinates.
    fn see(&self, light: V) -> Option<(i32, i32)> {
        let (right, up, forward) = self.axes();
        let d = mix(light, 1.0, self.at, -1.0);
        let depth = dot(d, forward);
        if depth < 0.05 {
            return None;
        }
        // 42 degrees across 1024 pixels.
        let focal = 512.0 / 21f64.to_radians().tan();
        let shake = || self.dice() as i32 % (2 * self.noise + 1) - self.noise;
        let x = (511.5 + dot(d, right) / depth * focal).round() as i32 + shake();
        let y = (383.5 + dot(d, up) / depth * focal).round() as i32 + shake();
        ((0..1024).contains(&x) && (0..768).contains(&y)).then_some((x, y))
    }

    fn dice(&self) -> u32 {
        let s = self.seed.get().wrapping_mul(1_664_525).wrapping_add(7);
        self.seed.set(s);
        s >> 16
    }

    /// This coordinate's share of the flicker.
    fn flip(&self, which: usize) -> i32 {
        if self.flicker > 0 && self.dice().is_multiple_of(self.flicker) {
            self.flips.set(self.flips.get() ^ 1 << which);
        }
        (self.flips.get() >> which & 1) as i32
    }

    /// The camera's four dots; 1023/1023 for none.
    pub fn dots(&self, room: &Room) -> [(i32, i32); 4] {
        let lights = [[-0.1, room.bar_y(), 0.0], [0.1, room.bar_y(), 0.0]];
        let mut seen = lights
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !room.off && room.covered != Some(*i))
            .map(|(_, l)| l)
            .chain(room.others.iter().copied())
            .filter_map(|l| self.see(l));
        std::array::from_fn(|i| {
            seen.next().map_or((1023, 1023), |(x, y)| {
                (x + self.flip(2 * i), y + self.flip(2 * i + 1))
            })
        })
    }

    /// At rest the accelerometer feels the floor pushing up: +x is left,
    /// +y back, +z up.
    pub fn accel(&self) -> [i32; 3] {
        let (right, up, forward) = self.axes();
        [-right[1], -forward[1], up[1]].map(|a| (a * 100.0).round() as i32)
    }

    /// Turning right and up by these rates (degrees a second, as seen in
    /// the room): yaw to the left, roll to the left and pitch down are
    /// positive.
    pub fn gyro(&self, yaw: f64, pitch: f64) -> [i32; 3] {
        let (s, c) = self.roll.sin_cos();
        // The remote is rolled: turning right is partly "up" to it.
        let own_right = yaw * c - pitch * s;
        let own_up = yaw * s + pitch * c;
        let rate = [-own_right, 0.0, -own_up];
        std::array::from_fn(|i| {
            ((rate[i] + self.gyro_zero[i]) * 8192.0 * 9.0 / 440.0).round() as i32
        })
    }
}
