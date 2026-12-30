//! Does somebody move the remote, or does it lie there?
//!
//! The camera's picture is never quite still. Somebody walks past the sensor
//! bar, a lamp goes on, the bar is switched off and on with the TV. None of
//! that is a movement, and none of it may bring a hand onto the screen, or a
//! remote on the table would show one over a film again and again.
//!
//! So this is not worked out anew from every picture. When the lights of the
//! bar have come to rest, the remote lies there ([`Lying`]) until they are
//! seen to move with it, or the bar is seen somewhere else.

use super::pointer::{P, add, dot, len, level, scale, sub};

/// With the remote on the table the dots still change between neighbouring
/// pixels, and at the edge of the screen one pixel turns the hand by five.
/// Lights that have on average stayed in an area of this size (pixels) for so
/// many seconds are at rest.
const FLICKER: f64 = 3.0;
pub(super) const LIES_AFTER: f64 = 3.0;
/// The average is taken over about so many seconds.
const FLICKER_SECS: f64 = 0.25;
/// A cushion gives way for a long time: what takes minutes is no movement.
const CREEP_SECS: f64 = 20.0;
/// Each light is a row of LEDs, half of it so many bar widths long. When
/// somebody stands in front of some of them, the middle of the others is up to
/// so far beside it: along the bar, never across it.
const COVERED: f64 = 0.1;
/// How wide a bar a few steps away looks (pixels).
pub(super) const WIDTH: f64 = 130.0;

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
    /// Where it belongs while the remote lies there.
    place: P,
}

impl Light {
    fn new(at: P, now: f64) -> Self {
        Self {
            at,
            seen: Some(now),
            mean: at,
            area: (at, at),
            since: now,
            place: at,
        }
    }

    fn is_at(&mut self, at: P, now: f64) {
        self.stays(now);
        self.at = at;
        self.seen = Some(now);
    }

    fn goes_to(&mut self, at: P, now: f64) {
        self.is_at(at, now);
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
        self.seen = Some(now);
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

    /// This is its place from now on.
    fn settles(&mut self, now: f64) {
        self.stays(now);
        self.place = self.mean;
    }

    /// Which of these it is, if none is further than `near` from its place or
    /// from where it was in the last picture.
    fn find(&self, dots: &[P], near: f64) -> Option<usize> {
        let last = self.seen.map_or(self.place, |_| self.at);
        let far = |d: &P| len(sub(*d, self.place)).min(len(sub(*d, last)));
        (0..dots.len())
            .min_by(|&a, &b| far(&dots[a]).total_cmp(&far(&dots[b])))
            .filter(|&i| far(&dots[i]) < near)
    }

    /// In view, with the remote on the table.
    fn lies_at(&mut self, at: P, now: f64) {
        let secs = self.seen.map_or(0.0, |seen| now - seen);
        self.is_at(at, now);
        let off = sub(self.mean, self.place);
        if len(off) < FLICKER {
            let k = 1.0 - (-secs / CREEP_SECS).exp();
            self.place = add(self.place, scale(off, k));
        }
    }

    /// How far it is from its place, as last seen and on average. If a part
    /// of it may be `covered`, that can be so far of it.
    fn off(&self, covered: P) -> (P, P) {
        let off = |at: P| {
            let v = sub(at, self.place);
            let n = dot(covered, covered).max(f64::MIN_POSITIVE);
            let part = (dot(v, covered) / n).clamp(-1.0, 1.0);
            sub(v, scale(covered, part))
        };
        (off(self.at), off(self.mean))
    }

    /// Which way it has left its place, if it has.
    fn has_left(&self, covered: P) -> Option<P> {
        let (last, mean) = self.off(covered);
        if len(last) > 1.5 * FLICKER {
            return Some(last);
        }
        (len(mean) > FLICKER).then_some(mean)
    }

    /// It may have, when the average gets there.
    fn is_leaving(&self) -> bool {
        len(sub(self.at, self.place)) > FLICKER && len(sub(self.at, self.mean)) > 0.1
    }
}

/// Nobody has moved the remote since the lights of the bar came to rest.
#[derive(Debug, Default, Clone)]
struct Lying {
    /// Where other lights were in view together with the bar's.
    lamps: Vec<P>,
    /// One that nobody knows, while none of the bar's is in view.
    other: Option<Light>,
}

impl Lying {
    /// A light on its own may be a lamp, unless it moves.
    fn follows(&mut self, others: &[P], covered: P, near: f64, now: f64) -> Option<P> {
        let known = (self.other).and_then(|l| Some((l, l.find(others, near)?)));
        self.other = match known {
            Some((mut light, i)) => {
                light.lies_at(others[i], now);
                Some(light)
            }
            None => others.first().map(|&at| Light::new(at, now)),
        };
        (self.other.filter(|l| l.has_left(covered).is_some())).map(|l| l.at)
    }

    /// In view together with the bar's: these are lamps.
    fn knows(&mut self, others: Vec<P>) {
        self.other = None;
        self.lamps.extend(others);
        // (The camera sees four lights.)
        let old = self.lamps.len().saturating_sub(4);
        self.lamps.drain(..old);
    }
}

/// What a picture says about the remote.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Look {
    /// It lies there, with so many of the bar's lights in view. (If they are
    /// `leaving` their places, the next picture may say something else, even
    /// if it is the same.)
    Lies { seen: usize, leaving: bool },
    /// Somebody has it in hand.
    Moves,
    /// Somebody seems to: this light goes with it, where there was none.
    Follows(P),
}

/// The lights of the bar, also while they are out of view.
#[derive(Debug, Default, Clone)]
pub(super) struct Lights {
    bar: [Option<Light>; 2],
    lying: Option<Lying>,
}

impl Lights {
    /// Something else says where the hand is, or somebody has the remote in
    /// hand without moving it.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// This is the bar.
    pub fn go_to(&mut self, bar: [Option<P>; 2], now: f64) {
        for (light, seen) in self.bar.iter_mut().zip(bar) {
            match (light, seen) {
                (Some(light), Some(at)) => light.goes_to(at, now),
                (Some(light), None) => light.goes_out(now),
                (light, seen) => *light = seen.map(|at| Light::new(at, now)),
            }
        }
    }

    /// Nobody has moved the remote for a while (as far as can be seen).
    pub fn at_rest(&self, now: f64) -> bool {
        let mut known = self.bar.iter().flatten().peekable();
        self.lying.is_some() || known.peek().is_some() && known.all(|l| l.rests(now))
    }

    /// [`Self::look`] has not heard of that yet.
    pub fn just_settled(&self, now: f64) -> bool {
        self.lying.is_none() && self.at_rest(now)
    }

    /// What these dots say. `width` is that of the bar, 0 when nobody knows,
    /// `roll` how it is turned in the picture, and `pair` says how wide a bar
    /// two lights could be.
    pub fn look(
        &mut self,
        dots: &[P],
        (width, roll): (f64, f64),
        pair: impl Fn(P, P) -> Option<f64>,
        now: f64,
    ) -> Look {
        if !self.at_rest(now) {
            return Look::Moves;
        }
        let new = self.lying.is_none();
        let mut lying = self.lying.take().unwrap_or_default();
        // So far from its place a light can be because a part of it is
        // covered. Further away it is another one.
        let covered = COVERED * if width > 0.0 { width } else { WIDTH };
        let near = covered + 2.0 * FLICKER;

        let mut others = dots.to_vec();
        for light in self.bar.iter_mut().flatten() {
            if new {
                light.settles(now);
            }
            match light.find(&others, near) {
                Some(i) => light.lies_at(others.swap_remove(i), now),
                None => light.goes_out(now),
            }
        }
        if new {
            lying.knows(others);
            others = Vec::new();
        }
        // (A lamp can be larger than the lights of the bar.)
        others.retain(|d| (lying.lamps.iter()).all(|l| len(sub(*d, *l)) >= 2.0 * near));
        // One end was covered ever since the remote first saw the bar.
        if width == 0.0
            && let [Some(end), other @ None] = &mut self.bar
            && end.seen.is_some()
            && let Some(i) = others.iter().position(|b| pair(end.at, *b).is_some())
        {
            *other = Some(Light::new(others.swap_remove(i), now));
        }
        let bar: Vec<&Light> = (self.bar.iter().flatten())
            .filter(|l| l.seen.is_some())
            .collect();

        // Two lights like the bar, and one of them is new: it is somewhere
        // else. (The other can be where something was before.)
        let elsewhere = |a: &P| {
            dots.iter().any(|b| {
                let both = bar.is_empty() && others.contains(b);
                pair(*a, *b).is_some_and(|w| both || (w / width).ln().abs() < 0.2)
            })
        };
        if bar.len() < 2 && others.iter().any(elsewhere) {
            return Look::Moves;
        }
        let covered = level((covered, 0.0), -roll);
        if bar.is_empty() {
            if let Some(at) = lying.follows(&others, covered, near, now) {
                return Look::Follows(at);
            }
        } else {
            // What is narrow and stands in front of the bar hides the inner
            // part of both lights. Whoever takes the remote up moves both the
            // same way, or turns it: that is across the bar.
            let ways = |part| -> Vec<P> { bar.iter().filter_map(|l| l.has_left(part)).collect() };
            if ways(covered).len() == bar.len()
                || matches!(ways((0.0, 0.0))[..], [a, b] if dot(a, b) > 0.0)
            {
                return Look::Moves;
            }
            lying.knows(others);
        }
        self.lying = Some(lying);
        Look::Lies {
            seen: bar.len(),
            leaving: bar.iter().any(|l| l.is_leaving()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 0.01;

    /// Side by side they could be the bar.
    fn pair(a: P, b: P) -> Option<f64> {
        let across = sub(b, a);
        (across.1.abs() < 0.2 * across.0.abs()).then(|| len(across))
    }

    /// The dots at this time, with a bar of 120 pixels.
    fn look(lights: &mut Lights, dots: &[P], now: f64) -> Look {
        lights.look(dots, (120.0, 0.0), pair, now)
    }

    const BAR: [P; 2] = [(-60.0, 0.0), (60.0, 0.0)];

    fn lies(seen: usize) -> Look {
        Look::Lies {
            seen,
            leaving: false,
        }
    }

    #[test]
    fn two_candles_that_look_like_the_bar_are_not_it() {
        let candles = [(-70.0, 200.0), (50.0, 200.0)];
        for lit in [4.0, 5.0] {
            let mut lights = Lights::default();
            lights.go_to(BAR.map(Some), 0.0);
            for now in [4.0, 5.0, 6.0] {
                let all = [BAR, candles].concat();
                let dots = &all[..if now < lit { 2 } else { 4 }];
                assert_eq!(look(&mut lights, dots, now), lies(2), "{lit}");
            }
            // The bar goes off, and somebody walks past the candles as well.
            assert_eq!(look(&mut lights, &candles, 7.0), lies(0));
            assert_eq!(look(&mut lights, &candles[1..], 8.0), lies(0));
            assert_eq!(look(&mut lights, &candles, 9.0), lies(0));
            let first = [BAR[0], candles[0], candles[1]];
            assert_eq!(look(&mut lights, &first, 10.0), lies(1));
        }
    }

    /// One end was covered when the remote first saw the bar.
    #[test]
    fn the_end_of_the_bar_that_shows_up_late_is_not_a_lamp() {
        let see =
            |lights: &mut Lights, dots: &[P], now: f64| lights.look(dots, (0.0, 0.0), pair, now);
        for (here, there) in [(BAR[0], BAR[1]), (BAR[1], BAR[0])] {
            let mut lights = Lights::default();
            lights.go_to([Some(here), None], 0.0);
            assert_eq!(see(&mut lights, &[here], 4.0), lies(1));
            // On its own it may be one. The next is one: the bar is level.
            assert_eq!(see(&mut lights, &[there], 4.5), lies(0));
            let lamp = (30.0, 200.0);
            assert_eq!(see(&mut lights, &[lamp, here], 5.0), lies(1));
            for now in [6.0, 7.0] {
                assert_eq!(see(&mut lights, &[lamp, there, here], now), lies(2));
            }
            assert_eq!(see(&mut lights, &[there], 8.0), lies(1));
        }
    }

    /// The other end is outside the picture.
    #[test]
    fn a_lamp_next_to_one_end_of_the_bar_is_not_the_other_end() {
        let mut lights = Lights::default();
        lights.go_to([Some(BAR[0]), None], 0.0);
        assert_eq!(look(&mut lights, &[BAR[0], (55.0, 10.0)], 4.0), lies(1));
        // The bar is known to be twice as wide.
        for now in [5.0, 6.0] {
            assert_eq!(look(&mut lights, &[BAR[0], (0.0, 3.0)], now), lies(1));
        }
    }

    #[test]
    fn two_new_lights_are_the_bar_from_wherever() {
        for wider in [0.6, 1.0, 1.6] {
            let mut lights = Lights::default();
            lights.go_to(BAR.map(Some), 0.0);
            assert_eq!(look(&mut lights, &BAR, 4.0), lies(2));
            assert_eq!(look(&mut lights, &[], 5.0), lies(0));
            let bar = BAR.map(|p| (wider * p.0, p.1 - 90.0));
            assert_eq!(look(&mut lights, &bar, 6.0), Look::Moves, "{wider}");
        }
    }

    /// Only a part of one light is left. How far its middle can be from its
    /// place says how near the bar is.
    #[test]
    fn a_light_that_is_covered_in_part_has_not_moved() {
        for (width, by, moves) in [
            (260.0, 20.0, false),
            (120.0, 11.0, false),
            (120.0, 17.0, true),
            (60.0, 11.0, true),
        ] {
            let left = (-width / 2.0, 0.0);
            let see = |lights: &mut Lights, dots: &[P], now: f64| {
                lights.look(dots, (width, 0.0), |_, _| None, now)
            };
            let mut lights = Lights::default();
            lights.go_to([Some(left), Some((width / 2.0, 0.0))], 0.0);
            assert_eq!(see(&mut lights, &[left], 4.0), lies(1));
            let look = see(&mut lights, &[add(left, (-by, 0.0))], 4.1);
            assert_eq!(look == Look::Moves, moves, "{width} {by}: {look:?}");
        }
    }

    #[test]
    fn two_lamps_one_after_the_other_are_no_movement() {
        let mut lights = Lights::default();
        lights.go_to(BAR.map(Some), 0.0);
        assert_eq!(look(&mut lights, &BAR, 4.0), lies(2));
        // Each of them goes on while somebody stands in front of the bar.
        for y in [100.0, 110.0, 100.0] {
            assert_eq!(look(&mut lights, &[(200.0, y)], 5.0), lies(0));
            assert_eq!(look(&mut lights, &BAR, 6.0), lies(2));
        }
        // One that moves is no lamp.
        assert_eq!(look(&mut lights, &[(200.0, 100.0)], 7.0), lies(0));
        let there = (200.0, 110.0);
        assert_eq!(look(&mut lights, &[there], 7.1), Look::Follows(there));
    }

    #[test]
    fn somebody_in_front_of_a_large_lamp_is_no_movement() {
        let lamp = (200.0, 100.0);
        let mut lights = Lights::default();
        lights.go_to(BAR.map(Some), 0.0);
        assert_eq!(look(&mut lights, &[BAR[0], BAR[1], lamp], 4.0), lies(2));
        // The bar is out of view, and half of the lamp.
        for y in [0.0, 25.0, 32.0, 25.0, 0.0] {
            assert_eq!(look(&mut lights, &[add(lamp, (0.0, y))], 5.0), lies(0));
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
        // An odd picture in the very moment it comes to rest isn't its place.
        let mut light = Light::new(at, 0.0);
        light.goes_to((104.0, 50.0), 4.0);
        light.settles(4.0);
        for i in 1..100 {
            light.lies_at(at, 4.0 + f64::from(i) * DT);
            assert_eq!(light.has_left((0.0, 0.0)), None, "{light:?}");
        }
    }
}
