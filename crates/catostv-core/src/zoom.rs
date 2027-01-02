//! Games of an old resolution, as large as the TV.
//!
//! Their picture is 640×480 or 1024×768, whatever the TV has. Some open a
//! window of that size. Others ask the X server for a screen of that size and
//! fill it; Xwayland says yes, and changes nothing. What they draw is small
//! then, or in a corner.
//!
//! While such a game is in front ([`crate::desk`] knows), the compositor
//! draws everything on that display larger, as it does on a 4K TV, until the
//! picture is as high or as wide as the display. It keeps its shape, and what
//! a hand or a mouse points at is right without any arithmetic. CatosTV never
//! shows itself that way ([`Zoom::flag`]).

use crate::display::{self, DisplayPrefs, Mode, Output};
use crate::error::Result;
use crate::heads::{Heads, PARTS, same_scale};
use crate::x11::Area;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// What is to be as large as the display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture {
    pub w: i32,
    pub h: i32,
    /// Where its display begins. (They lie side by side.)
    pub display: (i32, i32),
}

/// A difference nobody sees is not worth a flicker.
const WORTH: f32 = 0.02;

/// What is left over by the compositor's rounding stays empty: nothing is cut
/// off.
fn scale(p: &Picture, mode: &Mode) -> f32 {
    let fits = |has: u32, needs: i32| has as f32 / needs.max(1) as f32;
    let scale = fits(mode.width, p.w).min(fits(mode.height, p.h));
    (scale.clamp(0.5, 16.0) * PARTS).floor() / PARTS
}

/// The displays, as far as a picture needs them.
trait Displays {
    fn outputs(&self) -> Vec<Output>;
    fn draw(&mut self, scales: &[(String, f32)]) -> Result<()>;
}

impl Displays for Heads {
    fn outputs(&self) -> Vec<Output> {
        Heads::outputs(self)
    }

    fn draw(&mut self, scales: &[(String, f32)]) -> Result<()> {
        Heads::draw(self, scales)
    }
}

#[derive(Debug, Default)]
pub struct Zoom {
    /// What the displays are set for. `None`: as usual.
    picture: Option<Picture>,
    /// … and how large that makes its display, if anything had to be done.
    screen: Option<Area>,
    /// Somebody else has set them since.
    stale: bool,
    since: Option<Instant>,
    zoomed: Arc<AtomicBool>,
}

impl Zoom {
    /// Set while a display is drawn larger than usual.
    pub fn flag(&self) -> Arc<AtomicBool> {
        self.zoomed.clone()
    }

    pub fn is_for(&self, picture: Option<Picture>) -> bool {
        !self.stale && self.picture == picture
    }

    /// A display was given another size no longer ago than that.
    pub fn changed_within(&self, time: Duration) -> bool {
        self.since.is_some_and(|at| at.elapsed() < time)
    }

    /// The display with the picture, in the compositor's own measure.
    pub fn screen(&self) -> Option<Area> {
        self.screen
    }

    /// A window of the picture's display says how large that is now. After a
    /// TV was switched off and on it is as usual, and has to be done again.
    pub fn sees(&mut self, display: Area) {
        let off = |tv: Area| (tv.w - display.w).abs() > 2 || (tv.h - display.h).abs() > 2;
        self.stale |= self.screen.is_some_and(off);
    }

    /// Make this picture as large as its display, and everything else as
    /// usual.
    pub fn to(&mut self, prefs: &DisplayPrefs, picture: Option<Picture>) -> Result<()> {
        self.on(Heads::open(), prefs, picture)
    }

    fn on(
        &mut self,
        displays: Result<impl Displays>,
        prefs: &DisplayPrefs,
        picture: Option<Picture>,
    ) -> Result<()> {
        // (It is not tried over and over if it goes wrong.)
        self.picture = picture;
        self.stale = false;
        self.screen = None;
        let done = displays.and_then(|mut d| self.set(&mut d, prefs));
        self.zoomed.store(self.screen.is_some(), Relaxed);
        done
    }

    fn set(&mut self, displays: &mut impl Displays, prefs: &DisplayPrefs) -> Result<()> {
        let all = displays.outputs();
        let lit = || all.iter().filter(|o| o.enabled);
        let usual = |o: &Output| display::usual_scale(o, prefs);
        let larger = self.picture.and_then(|p| {
            let tv = lit().find(|o| o.position == Some(p.display))?;
            let mode = tv.current_mode()?;
            let scale = scale(&p, mode);
            let part = |n: u32| (n as f32 / scale) as i32;
            let (w, h) = (part(mode.width), part(mode.height));
            let (x, y) = p.display;
            let worth = (scale / usual(tv) - 1.0).abs() > WORTH;
            worth.then_some((tv, scale, Area { x, y, w, h }))
        });
        if let Some((.., screen)) = larger {
            self.screen = Some(screen);
            // Before anybody can see it.
            self.zoomed.store(true, Relaxed);
        }
        let is = |o: &Output| match larger {
            Some((tv, scale, _)) if tv.name == o.name => scale,
            _ => usual(o),
        };
        let all: Vec<_> = lit().map(|o| (o, is(o))).collect();
        let all = all.iter().filter(|(o, scale)| !same_scale(o.scale, *scale));
        let new: Vec<_> = all.map(|(o, scale)| (o.name.clone(), *scale)).collect();
        if new.is_empty() {
            return Ok(());
        }
        self.since = Some(Instant::now());
        displays.draw(&new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use std::cell::RefCell;

    const GAME: Picture = Picture {
        w: 1024,
        h: 768,
        display: (0, 0),
    };

    /// Displays that note what they are to be.
    struct Fake<'a> {
        all: Vec<Output>,
        asked: &'a RefCell<Vec<(String, f32)>>,
        refuses: bool,
    }

    impl Displays for Fake<'_> {
        fn outputs(&self) -> Vec<Output> {
            self.all.clone()
        }

        fn draw(&mut self, scales: &[(String, f32)]) -> Result<()> {
            self.asked.borrow_mut().extend_from_slice(scales);
            match self.refuses {
                true => Err(Error::msg("no")),
                false => Ok(()),
            }
        }
    }

    fn lit(name: &str, (width, height): (u32, u32), x: i32, scale: f32) -> Output {
        Output {
            enabled: true,
            position: Some((x, 0)),
            scale,
            modes: vec![Mode {
                width,
                height,
                current: true,
                ..Mode::default()
            }],
            ..Output::new(name, "")
        }
    }

    /// A TV, and the laptop's own display next to it.
    fn displays(tv: (u32, u32), scale: f32) -> Vec<Output> {
        let laptop = lit("eDP-1", (1366, 768), 1920, 1.0);
        vec![lit("HDMI-A-1", tv, 0, scale), laptop]
    }

    /// What is asked for, beginning with the displays as they are.
    fn asked(zoom: &mut Zoom, all: &[Output], picture: Option<Picture>) -> Vec<(String, f32)> {
        let asked = RefCell::default();
        let fake = Fake {
            all: all.to_vec(),
            asked: &asked,
            refuses: false,
        };
        let prefs = DisplayPrefs::default();
        zoom.on(Ok(fake), &prefs, picture).unwrap();
        asked.take()
    }

    fn tv(scale: f32) -> Vec<(String, f32)> {
        vec![("HDMI-A-1".to_string(), scale)]
    }

    const FULL_HD: (u32, u32) = (1920, 1080);
    const UHD: (u32, u32) = (3840, 2160);

    #[test]
    fn a_picture_fills_the_height_or_the_width() {
        let scale = |w: i32, h: i32, width: u32, height: u32| {
            let mode = Mode {
                width,
                height,
                ..Mode::default()
            };
            super::scale(&Picture { w, h, ..GAME }, &mode)
        };
        assert_eq!(scale(1024, 768, 1920, 1080), 1.40625);
        assert_eq!(scale(640, 480, 1920, 1080), 2.25);
        assert_eq!(scale(1280, 720, 1920, 1080), 1.5);
        assert_eq!(scale(640, 480, 3840, 2160), 4.5);
        // The width is what it touches first.
        assert_eq!(scale(1280, 600, 1920, 1080), 1.5);
        // Larger than the TV: smaller, then.
        assert_eq!(scale(2560, 1440, 1920, 1080), 0.75);
        // Nothing is ever cut off.
        for (w, h) in [
            (800, 600),
            (1366, 768),
            (1440, 900),
            (720, 400),
            (1152, 864),
        ] {
            let s = scale(w, h, 1920, 1080);
            assert!(1920.0 / s >= w as f32 && 1080.0 / s >= h as f32, "{w}×{h}");
            let left = (1920.0 / s - w as f32).min(1080.0 / s - h as f32);
            assert!(left < 5.0, "{w}×{h}: {left} left over");
        }
    }

    #[test]
    fn only_the_display_with_the_picture_is_drawn_larger() {
        let mut zoom = Zoom::default();
        let flag = zoom.flag();
        let usual = displays(FULL_HD, 1.0);
        assert_eq!(asked(&mut zoom, &usual, Some(GAME)), tv(1.40625));
        let screen = Area {
            x: 0,
            y: 0,
            w: 1365,
            h: 768,
        };
        assert_eq!((zoom.screen(), flag.load(Relaxed)), (Some(screen), true));
        assert!(zoom.is_for(Some(GAME)) && !zoom.is_for(None));
        // It is over.
        let set = asked(&mut zoom, &displays(FULL_HD, 1.40625), None);
        assert_eq!(set, tv(1.0));
        assert_eq!((zoom.screen(), flag.load(Relaxed)), (None, false));
        // On the other one.
        let there = Picture {
            display: (1920, 0),
            w: 683,
            h: 384,
        };
        let set = asked(&mut zoom, &usual, Some(there));
        assert_eq!(set, [("eDP-1".to_string(), 2.0)]);
    }

    #[test]
    fn what_fills_the_tv_anyway_changes_nothing() {
        let mut zoom = Zoom::default();
        let full = |w, h| Some(Picture { w, h, ..GAME });
        for (w, h) in [(1920, 1080), (1900, 1070)] {
            let set = asked(&mut zoom, &displays(FULL_HD, 1.0), full(w, h));
            assert!(set.is_empty() && zoom.screen().is_none(), "{w}×{h}");
        }
        let hour = Duration::from_secs(3600);
        assert!(!zoom.changed_within(hour));
        // On a 4K TV everything is twice as large as it is, except this.
        let set = asked(&mut zoom, &displays(UHD, 2.0), full(1920, 1080));
        assert!(set.is_empty());
        let set = asked(&mut zoom, &displays(UHD, 2.0), full(2560, 1440));
        assert_eq!(set, tv(1.5));
        assert!(zoom.changed_within(hour) && !zoom.changed_within(Duration::ZERO));
        assert_eq!(asked(&mut zoom, &displays(UHD, 1.5), None), tv(2.0));
    }

    #[test]
    fn a_tv_that_was_off_is_set_again() {
        let mut zoom = Zoom::default();
        let usual = displays(FULL_HD, 1.0);
        asked(&mut zoom, &usual, Some(GAME));
        let is = |w, h| Area { x: 0, y: 0, w, h };
        zoom.sees(is(1366, 768));
        assert!(zoom.is_for(Some(GAME)));
        zoom.sees(is(1920, 1080));
        assert!(!zoom.is_for(Some(GAME)) && !zoom.is_for(None));
        assert_eq!(asked(&mut zoom, &usual, Some(GAME)), tv(1.40625));
        assert!(zoom.is_for(Some(GAME)));
        // (Without a picture nobody looks.)
        asked(&mut zoom, &displays(FULL_HD, 1.40625), None);
        zoom.sees(is(1, 1));
        assert!(zoom.is_for(None));
    }

    #[test]
    fn a_compositor_that_refuses_is_not_asked_over_and_over() {
        let mut zoom = Zoom::default();
        let (prefs, asks) = (DisplayPrefs::default(), RefCell::default());
        let fake = Fake {
            all: displays(FULL_HD, 1.0),
            asked: &asks,
            refuses: true,
        };
        assert!(zoom.on(Ok(fake), &prefs, Some(GAME)).is_err());
        assert!(zoom.is_for(Some(GAME)));
        // One that says nothing about displays.
        let none: Result<Heads> = Err(Error::msg("none"));
        assert!(zoom.on(none, &prefs, None).is_err());
        assert!(zoom.is_for(None) && !zoom.flag().load(Relaxed));
        // A display that is not there.
        let gone = Picture {
            display: (500, 0),
            ..GAME
        };
        let set = asked(&mut zoom, &displays(FULL_HD, 1.0), Some(gone));
        assert!(set.is_empty() && !zoom.flag().load(Relaxed));
    }
}
