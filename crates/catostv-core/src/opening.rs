//! An app that is opening: how long its picture stays, from the press until its
//! first window and between the windows it starts with.
//!
//! Most apps are there within seconds. Some download themselves when they are
//! opened for the first time, and have no window for that: Steam's first
//! 500 MB go by without one. To somebody who sees Home again meanwhile nothing
//! has happened, and the second press starts a second Steam: two updaters,
//! each of which spoils what the other one has unpacked.

use crate::desk::Open;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// An app this young may close its window only to open another one.
const YOUNG: Duration = Duration::from_secs(60);

/// A window that fills the TV for so long is there to stay. (Some are large
/// for a moment before they are given the size they are made for.)
const SETTLED: Duration = Duration::from_secs(2);

/// What kind of start this is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Start {
    #[default]
    Usual,
    /// CatosTV has never seen a window of this app.
    First,
    /// Android says itself what becomes of its apps.
    Android,
    /// … and has to start first.
    ColdAndroid,
}

impl Start {
    /// So long the app may take for its first window: its picture stays, and
    /// it is not started a second time.
    pub fn limit(self) -> Duration {
        Duration::from_secs(match self {
            Self::Android => 30,
            Self::Usual | Self::ColdAndroid => 60,
            Self::First => 15 * 60,
        })
    }
}

/// What comes when the last window of an app is gone and the app runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    Home,
    /// Home, and if no other window follows at once, its picture.
    HomeFirst,
    /// Its picture: it is about to open the next one.
    Picture,
}

/// The app that was started last, and what its windows have been like.
#[derive(Debug, Clone)]
pub struct Started {
    pub app: String,
    pub at: Instant,
    start: Start,
    /// It has had a window.
    window: bool,
    /// One that fills the TV is there, since then.
    fills: Option<Instant>,
    /// … or has been.
    settled: bool,
}

impl Started {
    pub fn new(app: &str, at: Instant, start: Start) -> Self {
        Self {
            app: app.into(),
            at,
            start,
            window: false,
            fills: None,
            settled: false,
        }
    }

    /// The windows there are now.
    pub fn look(&mut self, open: &[Open], now: Instant) {
        let mut its = open.iter().filter(|o| o.app == self.app).peekable();
        self.window |= its.peek().is_some();
        if its.any(|o| o.window.maximized || o.window.fullscreen) {
            let since = *self.fills.get_or_insert(now);
            self.settled |= now.duration_since(since) >= SETTLED;
        } else {
            self.fills = None;
        }
    }

    /// Its windows may be called anything ([`crate::desk::Now::starting`]).
    pub fn is_young(&self, now: Instant) -> bool {
        let age = now.duration_since(self.at);
        age < YOUNG || !self.window && age < self.start.limit()
    }

    /// Its last window is gone. `by_hand`: somebody has just pressed or moved
    /// something, and may well have closed it.
    pub fn last_window_gone(&self, by_hand: bool, now: Instant) -> Then {
        match (self.settled, by_hand) {
            (false, false) => Then::Picture,
            (false, true) => Then::HomeFirst,
            (true, false) if self.is_young(now) => Then::HomeFirst,
            (true, _) => Then::Home,
        }
    }
}

/// The apps CatosTV has seen a window of: one id per line in a file.
#[derive(Debug, Default)]
pub struct Seen {
    path: PathBuf,
    ids: BTreeSet<String>,
}

impl Seen {
    pub fn load(path: PathBuf) -> Self {
        let ids = std::fs::read_to_string(&path).unwrap_or_default();
        let ids = ids.lines().map(String::from).collect();
        Self { path, ids }
    }

    pub fn has(&self, app: &str) -> bool {
        self.ids.contains(app)
    }

    pub fn add(&mut self, app: &str) -> std::io::Result<()> {
        if !self.ids.insert(app.into()) {
            return Ok(());
        }
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let all: String = self.ids.iter().map(|id| format!("{id}\n")).collect();
        std::fs::write(&self.path, all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::Window;

    const STEAM: &str = "flatpak-com-valvesoftware-steam";

    fn window(app: &str, fills: bool) -> Open {
        let mut desk = crate::desk::Desk::default();
        let app = crate::desk::App {
            id: app.into(),
            names: vec![app.into()],
            ..Default::default()
        };
        let window = Window {
            id: 1,
            app_id: app.id.clone(),
            maximized: fills,
            ..Default::default()
        };
        let now = crate::desk::Now {
            apps: std::slice::from_ref(&app),
            ..Default::default()
        };
        desk.look(&[window], &now);
        desk.open()[0].clone()
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn the_first_start_of_an_app_may_take_minutes() {
        // 500 MB through a slow line.
        assert!(Start::First.limit() >= secs(600));
        assert!(Start::Usual.limit() <= secs(60));
    }

    #[test]
    fn until_it_has_had_a_window_any_new_one_may_be_its() {
        let t = Instant::now();
        let mut steam = Started::new(STEAM, t, Start::First);
        assert!(steam.is_young(t + secs(400)));
        assert!(!steam.is_young(t + secs(3600)), "it has none, it seems");
        steam.look(&[window("other", true)], t + secs(300));
        assert!(steam.is_young(t + secs(400)), "somebody else's");
        steam.look(&[window(STEAM, false)], t + secs(300));
        assert!(!steam.is_young(t + secs(400)));
        assert!(!Started::new(STEAM, t, Start::Usual).is_young(t + secs(70)));
    }

    #[test]
    fn between_the_small_windows_of_a_start_its_picture_shows() {
        let t = Instant::now();
        let mut steam = Started::new(STEAM, t, Start::First);
        // The updater, for minutes: it was made large, for a moment.
        steam.look(&[window(STEAM, true)], t + secs(200));
        steam.look(&[window(STEAM, false)], t + secs(201));
        steam.look(&[window(STEAM, false)], t + secs(500));
        steam.look(&[], t + secs(501));
        let now = t + secs(501);
        assert_eq!(steam.last_window_gone(false, now), Then::Picture);
        // Somebody pressed something: closed it, or signed in.
        assert_eq!(steam.last_window_gone(true, now), Then::HomeFirst);
    }

    #[test]
    fn an_app_that_goes_to_the_tray_leads_to_home() {
        let t = Instant::now();
        let mut steam = Started::new(STEAM, t, Start::Usual);
        steam.look(&[window(STEAM, true)], t + secs(5));
        steam.look(&[window(STEAM, true)], t + secs(8));
        steam.look(&[], t + secs(20));
        // A launcher that makes room for its game.
        let now = t + secs(20);
        assert_eq!(steam.last_window_gone(false, now), Then::HomeFirst);
        // Closed with the X: that is what somebody wanted.
        assert_eq!(steam.last_window_gone(true, now), Then::Home);
        let now = t + secs(900);
        assert_eq!(steam.last_window_gone(false, now), Then::Home);
    }

    #[test]
    fn apps_that_have_had_a_window_are_remembered() {
        let dir = std::env::temp_dir().join(format!("catostv-seen-{}", std::process::id()));
        let path = dir.join("state/seen-apps");
        let mut seen = Seen::load(path.clone());
        assert!(!seen.has(STEAM));
        seen.add(STEAM).unwrap();
        seen.add("firefox").unwrap();
        seen.add(STEAM).unwrap();
        assert!(seen.has(STEAM));
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, format!("firefox\n{STEAM}\n"));
        let again = Seen::load(path);
        assert!(again.has(STEAM) && again.has("firefox") && !again.has("fire"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
