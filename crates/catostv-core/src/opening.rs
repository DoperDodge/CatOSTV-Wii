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
    /// One is there, since then.
    here: Option<Instant>,
    /// … or was, before the last one went.
    came: Option<Instant>,
    /// One that fills the TV is there, since then.
    fills: Option<Instant>,
    /// … or has been.
    settled: bool,
    /// It was started once more by CatosTV itself.
    again: bool,
}

impl Started {
    pub fn new(app: &str, at: Instant, start: Start) -> Self {
        Self {
            app: app.into(),
            at,
            start,
            window: false,
            here: None,
            came: None,
            fills: None,
            settled: false,
            again: false,
        }
    }

    /// The first try ended in the middle ([`Starting::ended`]).
    pub fn again(self) -> Self {
        Self {
            again: true,
            ..self
        }
    }

    /// The windows there are now.
    pub fn look(&mut self, open: &[Open], now: Instant) {
        let mut its = open.iter().filter(|o| o.app == self.app).peekable();
        self.window |= its.peek().is_some();
        self.here = its.peek().map(|_| self.here.unwrap_or(now));
        self.came = self.here.or(self.came);
        if its.any(|o| o.window.maximized || o.window.fullscreen) {
            let since = *self.fills.get_or_insert(now);
            self.settled |= now.duration_since(since) >= SETTLED;
        } else {
            self.fills = None;
        }
    }

    /// Its windows may be called anything ([`crate::desk::Now::starting`]),
    /// as long as none of them has stayed.
    pub fn is_young(&self, now: Instant) -> bool {
        let age = now.duration_since(self.at);
        age < YOUNG || !self.settled && age < self.start.limit()
    }

    /// It has never been there before, and isn't yet.
    pub fn is_first(&self) -> bool {
        self.start == Start::First && !self.settled
    }

    /// Its last window is gone. `press`: so long ago somebody has pressed
    /// something, and may well have closed it.
    pub fn last_window_gone(&self, press: Option<Duration>, now: Instant) -> Then {
        // (Before its window was there it was the press that has started it.)
        let since = self.came.map(|t| now.saturating_duration_since(t));
        let by_hand = press.is_some_and(|ago| since.is_none_or(|t| ago <= t));
        match (self.settled, by_hand) {
            (false, false) => Then::Picture,
            (false, true) => Then::HomeFirst,
            (true, false) if self.is_young(now) => Then::HomeFirst,
            (true, _) => Then::Home,
        }
    }
}

/// What was started a moment ago. Nobody may know what its window is called.
#[derive(Debug, Clone, Default)]
pub struct Starting {
    last: Option<Started>,
    /// A hidden app that was started before that and has no window yet: the
    /// next one may be its, and then nobody must see it in Recents.
    overtaken: Option<Started>,
}

impl Starting {
    pub fn add(&mut self, new: Started, hidden: impl Fn(&str) -> bool) {
        let before = self.last.take();
        let waits = before.filter(|b| !b.window && b.app != new.app && hidden(&b.app));
        self.overtaken = waits.or(self.overtaken.take().filter(|o| o.app != new.app));
        self.last = Some(new);
    }

    /// This app runs no more. `true`: it has ended in the middle of its start,
    /// for the first time.
    pub fn ended(&mut self, app: &str, now: Instant) -> bool {
        self.overtaken.take_if(|s| s.app == app);
        let it = self.last.take_if(|s| s.app == app);
        it.is_some_and(|s| !s.settled && !s.again && s.is_young(now))
    }

    pub fn look(&mut self, open: &[Open], now: Instant) {
        for s in [&mut self.last, &mut self.overtaken].into_iter().flatten() {
            s.look(open, now);
        }
        self.overtaken.take_if(|o| o.window || !o.is_young(now));
    }

    pub fn of(&self, app: &str) -> Option<&Started> {
        self.last.as_ref().filter(|s| s.app == app)
    }

    /// For [`crate::desk::Now`].
    pub fn last(&self, now: Instant) -> Option<&str> {
        let last = self.last.as_ref().filter(|s| s.is_young(now));
        last.map(|s| s.app.as_str())
    }

    pub fn overtaken(&self) -> Option<&str> {
        self.overtaken.as_ref().map(|s| s.app.as_str())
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

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Somebody presses something right now.
    const PRESS: Option<Duration> = Some(Duration::ZERO);

    #[test]
    fn the_first_start_of_an_app_may_take_minutes() {
        // 500 MB through a slow line.
        assert!(Start::First.limit() >= secs(600));
        assert!(Start::Usual.limit() <= secs(60));
    }

    #[test]
    fn until_one_of_its_windows_stays_any_new_one_may_be_its() {
        let t = Instant::now();
        let mut steam = Started::new(STEAM, t, Start::First);
        assert!(steam.is_young(t + secs(400)));
        assert!(!steam.is_young(t + secs(3600)), "it has none, it seems");
        steam.look(&[window("other", true)], t + secs(300));
        assert!(steam.is_young(t + secs(400)), "somebody else's");
        // "Reconfiguring Steam …". The next one doesn't even have a name.
        steam.look(&[window(STEAM, false)], t + secs(300));
        assert!(steam.is_young(t + secs(400)));
        steam.look(&[window(STEAM, true)], t + secs(410));
        steam.look(&[window(STEAM, true)], t + secs(420));
        assert!(!steam.is_young(t + secs(430)));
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
        assert_eq!(steam.last_window_gone(None, now), Then::Picture);
        // Somebody pressed something: closed it, or signed in.
        assert_eq!(steam.last_window_gone(PRESS, now), Then::HomeFirst);
    }

    /// The press that has started the app is not one that closes its picture.
    #[test]
    fn only_a_press_since_a_window_came_can_have_closed_it() {
        let t = Instant::now();
        let mut kodi = Started::new("kodi", t, Start::Usual);
        kodi.look(&[], t + ms(500));
        kodi.look(&[window("kodi", false)], t + ms(1000));
        kodi.look(&[], t + ms(1700));
        let gone = |ago| kodi.last_window_gone(Some(ms(ago)), t + ms(1800));
        assert_eq!(gone(1700), Then::Picture);
        assert_eq!(gone(300), Then::HomeFirst);
        // The next one has a while of its own.
        kodi.look(&[window("kodi", false)], t + ms(2500));
        let gone = |ago| kodi.last_window_gone(Some(ms(ago)), t + ms(3000));
        assert_eq!(gone(700), Then::Picture);
        assert_eq!(gone(200), Then::HomeFirst);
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
        assert_eq!(steam.last_window_gone(None, now), Then::HomeFirst);
        // Closed with the X: that is what somebody wanted.
        assert_eq!(steam.last_window_gone(PRESS, now), Then::Home);
        let now = t + secs(900);
        assert_eq!(steam.last_window_gone(None, now), Then::Home);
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

    #[test]
    fn a_hidden_app_is_remembered_until_it_has_a_window() {
        let t = Instant::now();
        let hidden = |app: &str| app == "diary";
        let started = |app: &str| Started::new(app, t, Start::Usual);
        let mut s = Starting::default();
        s.add(started("steam"), hidden);
        s.add(started("diary"), hidden);
        assert_eq!((s.last(t), s.overtaken()), (Some("diary"), None));
        s.add(started("firefox"), hidden);
        assert_eq!((s.last(t), s.overtaken()), (Some("firefox"), Some("diary")));
        s.look(&[window("firefox", true)], t);
        assert_eq!(s.overtaken(), Some("diary"));
        // An app that has ended has no window to wait for.
        let mut ended = s.clone();
        ended.ended("firefox", t);
        assert_eq!((ended.last(t), ended.overtaken()), (None, Some("diary")));
        ended.ended("diary", t);
        assert_eq!(ended.overtaken(), None);
        // Nor has one that doesn't come.
        let mut late = s.clone();
        late.look(&[], t + YOUNG);
        assert_eq!((late.last(t + YOUNG), late.overtaken()), (None, None));
        s.look(&[window("diary", true)], t);
        assert_eq!(s.overtaken(), None);
        // Opened once more, it is simply the last one.
        s.add(started("diary"), hidden);
        s.add(started("firefox"), hidden);
        s.add(started("diary"), hidden);
        assert_eq!((s.last(t), s.overtaken()), (Some("diary"), None));
    }

    #[test]
    fn it_is_known_whether_an_app_ends_in_the_middle_of_its_start() {
        let t = Instant::now();
        let hidden = |_: &str| false;
        let first = || Started::new(STEAM, t, Start::First);
        let mut s = Starting::default();
        s.add(first(), hidden);
        s.look(&[window(STEAM, false)], t + secs(95));
        assert!(s.of(STEAM).unwrap().is_first());
        assert!(!s.ended("firefox", t + secs(104)));
        assert!(s.clone().ended(STEAM, t + secs(104)));
        assert!(!s.clone().ended(STEAM, t + secs(3600)));
        // It was there.
        s.look(&[window(STEAM, true)], t + secs(110));
        s.look(&[window(STEAM, true)], t + secs(115));
        assert!(!s.of(STEAM).unwrap().is_first());
        assert!(!s.ended(STEAM, t + secs(120)));
        // Once is enough.
        s.add(first().again(), hidden);
        assert!(!s.ended(STEAM, t + secs(5)));
        assert_eq!(s.last(t), None);
    }
}
