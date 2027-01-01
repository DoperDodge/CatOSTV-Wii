//! The App desktop: which window is in front there, which app it counts as,
//! and which one comes next when it goes.
//!
//! In front is a window, not an app. A launcher and the game it started are
//! both there, one behind the other, and only one of them is an app on Home.
//! The other one is a *stranger*: it has a name of its own to keep its
//! choices under ([`stranger`]), its own card in Recents, and knows which app
//! it was opened from, which is where it leads back to.
//!
//! Android is not part of this: all its apps show in one window, and which of
//! them is in front only Android knows.

use crate::apps::{AppEntry, AppSource, FILES_COMMAND, FIN_COMMAND};
use crate::cattube;
use crate::playback::Source;
use crate::settings::AppView;
use crate::toplevel::matches;
use crate::windows::{Act, Window, Windows};
use crate::x11;
use std::os::fd::{AsFd, OwnedFd};

/// CatosTV's own window.
pub const SHELL: &str = "catostv-shell";

/// Windows that ask something for the app in front (which file to open, may
/// it do that): they count as that app's.
const ASKING: [&str; 5] = [
    "xdg-desktop-portal*",
    "org.freedesktop.impl.portal.*",
    "zenity",
    "kdialog",
    "polkit*",
];

/// An app, as far as its windows are concerned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct App {
    pub id: String,
    /// What its windows are called (see [`matches`]); one that plays a video
    /// comes first.
    pub names: Vec<String>,
    /// Mouse mode is chosen for it.
    pub mouse: bool,
    pub android: bool,
    /// Kept behind the PIN: Recents does not show it.
    pub hidden: bool,
}

/// What the windows of this app may be called. `class`: what its desktop file
/// says ([`crate::desktop::DesktopEntry::wm_class`]). If it is something else
/// again, the first one it opens tells ([`Desk`]).
pub fn names(app: &AppEntry, class: Option<&str>) -> Vec<String> {
    match app.command.as_str() {
        FIN_COMMAND => return vec![Source::Catfyn.window().into()],
        FILES_COMMAND => return vec![Source::Player.window().into()],
        _ => {}
    }
    match &app.source {
        AppSource::Android { .. } => vec![],
        AppSource::Website { .. } => vec![app.id.clone()],
        // "com.valvesoftware.Steam" calls its window "steam".
        AppSource::Flatpak { app_id } => {
            let class = class.or_else(|| app_id.rsplit('.').next());
            let all = [Some(app_id.as_str()), class];
            all.into_iter().flatten().map(String::from).collect()
        }
        AppSource::Configured => {
            let program = app.program();
            let name = program.rsplit('/').next().unwrap_or_default();
            match name {
                "" => vec![],
                cattube::BINARY => {
                    let player = Source::CatTube.window();
                    vec![player.into(), cattube::WINDOW.into()]
                }
                _ => vec![format!("{name}-player"), name.into()],
            }
        }
    }
}

impl App {
    fn owns(&self, window: &Window) -> bool {
        self.names.iter().any(|n| matches(&window.app_id, n))
    }
}

/// What a window that belongs to no app on Home keeps its choices under. The
/// version of a game is not part of it ("Minecraft* 1.21.4").
pub fn stranger(window: &Window) -> String {
    let name = if window.app_id.is_empty() {
        &window.title
    } else {
        &window.app_id
    };
    let mut key = String::from("window:");
    for word in name.split_whitespace() {
        let digits = |c: char| c.is_ascii_digit() || c == '.';
        if key.len() > "window:".len() {
            if word.trim_start_matches('v').chars().all(digits) {
                break;
            }
            key.push('-');
        }
        let plain = |c: &char| c.is_alphanumeric() || "._-".contains(*c);
        key.extend(word.to_lowercase().chars().filter(plain));
    }
    key
}

pub fn is_stranger(id: &str) -> bool {
    id.starts_with("window:")
}

fn is_android(window: &Window) -> bool {
    matches(&window.app_id, "waydroid*")
}

fn asks(window: &Window) -> bool {
    ASKING.iter().any(|a| matches(&window.app_id, a))
}

/// A window of an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub window: Window,
    /// The app's id, or what [`stranger`] says.
    pub app: String,
    /// The app that was in front when it came, if it is another one.
    pub from: Option<String>,
    /// Its process, where the X server says so ([`Desk::hears`]).
    pub pid: Option<u32>,
    /// So often the X server was asked about it.
    asked: u8,
}

/// Most windows are none of the X server's, and a new one may still be
/// getting its title: so often it is asked about one.
const ASKS: u8 = 8;

/// Something that can be gone back to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    Window(u64),
    /// An Android app, or one without a window.
    App(String),
}

/// What the rest of CatosTV knows.
#[derive(Debug, Clone, Copy, Default)]
pub struct Now<'a> {
    /// CatosTV's window is behind an app.
    pub behind: bool,
    pub apps: &'a [App],
    /// What counts as the app in front.
    pub front: Option<&'a str>,
    /// An app that was started a moment ago.
    pub starting: Option<&'a str>,
}

/// What follows from a look at the windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A new window while CatosTV is in front: go there.
    Opened(u64),
    /// Another window is in front, or it counts as another app now.
    Front(Open),
    /// The window in front is gone or put away: this one comes next.
    Next(u64),
    /// … nothing does. Said again and again, until [`Desk::away`]: some
    /// programs close their window to open another one.
    Nothing {
        app: String,
        /// It was put away, and is still there.
        minimized: bool,
    },
}

/// The App desktop.
#[derive(Debug, Default)]
pub struct Desk {
    /// The apps' windows, the one used last first.
    open: Vec<Open>,
    /// The one that is in front, or was before CatosTV came. It may be gone.
    front: Option<Open>,
    /// … which is settled: it went while CatosTV was in front.
    away: bool,
    /// The places that were in front, the last one first. (The compositor
    /// puts windows in front, too, when another one goes.)
    used: Vec<Place>,
    /// (app, what it calls its windows), where only looking could tell.
    seen: Vec<(String, String)>,
    /// The first look only says what there is.
    looked: bool,
}

impl Desk {
    pub fn open(&self) -> &[Open] {
        &self.open
    }

    pub fn used(&self) -> &[Place] {
        &self.used
    }

    /// The window that is in front, or was before CatosTV came.
    pub fn front(&self) -> Option<&Open> {
        self.get(self.front.as_ref()?.window.id)
    }

    fn get(&self, id: u64) -> Option<&Open> {
        self.open.iter().find(|o| o.window.id == id)
    }

    /// The card of what is in front ([`cards`]), if it has one.
    pub fn front_card(&self, apps: &[App]) -> Option<Place> {
        let mut o = self.front()?;
        while let Some(up) = o.window.parent.and_then(|p| self.get(p)) {
            o = up;
        }
        let from = home_app(&self.open, &o.app);
        let hidden = |a: &App| a.hidden && [&o.app, &from].contains(&&a.id);
        (!apps.iter().any(hidden)).then_some(Place::Window(o.window.id))
    }

    /// Is it there to be looked at?
    fn shows(&self, id: u64) -> bool {
        self.get(id).is_some_and(|o| !o.window.minimized)
    }

    /// The windows, in the order of [`Self::used`].
    fn ranked(&self) -> impl Iterator<Item = &Open> {
        self.used.iter().filter_map(|place| match place {
            Place::Window(id) => self.get(*id),
            Place::App(_) => None,
        })
    }

    /// An Android app is in front.
    pub fn android(&mut self, app: &str) {
        self.front = None;
        self.came(Place::App(app.to_string()));
    }

    /// This window is about to be in front.
    pub fn goes_to(&mut self, id: u64) {
        self.front = self.get(id).cloned();
        self.away = false;
        self.came(Place::Window(id));
    }

    /// CatosTV takes over: what was in front is over.
    pub fn away(&mut self) {
        self.away = true;
    }

    fn came(&mut self, place: Place) {
        if self.used.first() != Some(&place) {
            self.used.retain(|p| *p != place);
            self.used.insert(0, place);
        }
    }

    /// Which window to show for this app: the one that plays a video, or the
    /// one that was used last.
    pub fn window_of(&self, app: &App) -> Option<u64> {
        let mine = |o: &&Open| o.app == app.id || app.owns(&o.window);
        let player = |o: &&Open| o.window.app_id.ends_with("-player");
        let all = || self.ranked().filter(mine);
        all()
            .find(player)
            .or_else(|| all().find(|o| !o.window.minimized))
            .or_else(|| all().next())
            .map(|o| o.window.id)
    }

    /// Where Quick settings over this app lead back to: the window they came
    /// over, or what comes after it.
    pub fn back_to(&self, app: &App) -> Option<u64> {
        let front = self.front.as_ref();
        let front = front.filter(|o| o.app == app.id || app.owns(&o.window));
        let there = |o: &&Open| self.get(o.window.id).is_some();
        front
            .filter(there)
            .map(|o| o.window.id)
            .or_else(|| self.next(front?))
            .or_else(|| self.window_of(app))
    }

    /// The app on Home that stands behind this one: the launcher of a game.
    pub fn home_app(&self, app: &str) -> String {
        home_app(&self.open, app)
    }

    /// The X server may know more about a window than the compositor says.
    pub fn asks(&self) -> bool {
        self.open.iter().any(|o| o.asked < ASKS)
    }

    /// What the X server says ([`x11::windows`]): about these windows it is
    /// known from now on.
    pub fn hears(&mut self, all: &[x11::Window]) -> Vec<(u64, x11::Window)> {
        let mut found = Vec::new();
        for o in self.open.iter_mut().filter(|o| o.asked < ASKS) {
            o.asked += 1;
            let is = |x: &&x11::Window| (&x.class, &x.title) == (&o.window.app_id, &o.window.title);
            if let Some(x) = all.iter().find(is) {
                o.asked = ASKS;
                o.pid = x.pid;
                found.push((o.window.id, x.clone()));
            }
        }
        found
    }

    /// Look at the windows there are (`all`: the one used last first).
    pub fn look(&mut self, all: &[Window], now: &Now) -> Vec<Event> {
        let mut events = Vec::new();
        let before = std::mem::take(&mut self.open);
        let nameless = |w: &Window| w.app_id.is_empty() && w.title.is_empty();
        let mut new = None;
        for w in all {
            if w.app_id == SHELL || is_android(w) || nameless(w) {
                continue;
            }
            let old = before.iter().find(|o| o.window.id == w.id);
            if old.is_none() && self.looked && new.is_none() {
                new = Some(w.id);
            }
            let old = old.filter(|o| o.window.app_id == w.app_id);
            if old.is_none() && self.must_be_of_the_new_app(w, &before, all, now) {
                let app = now.starting.unwrap_or_default().to_string();
                self.seen.push((app, w.app_id.clone()));
            }
            let mut from = match old {
                Some(o) => o.from.clone(),
                // Those that were there already: who knows.
                None => now.front.filter(|_| self.looked).map(str::to_string),
            };
            // An app may have been installed meanwhile.
            let app = self.owner(w, all, now);
            let app = app
                .or_else(|| old.map(|o| o.app.clone()))
                .unwrap_or_else(|| match &from {
                    Some(from) if asks(w) => from.clone(),
                    _ => stranger(w),
                });
            // Where its first window was opened from counts for the next one
            // (a game goes full screen with another window, say).
            if old.is_none() && is_stranger(&app) {
                let mut known = before.iter().chain(&self.front);
                if let Some(first) = known.find(|o| o.app == app) {
                    from = first.from.clone();
                }
            }
            self.open.push(Open {
                window: w.clone(),
                from: from.filter(|f| *f != app),
                app,
                pid: old.and_then(|o| o.pid),
                asked: old.map_or(0, |o| o.asked),
            });
        }
        self.looked = true;
        self.pass_on(&before);
        let gone = |p: &Place| matches!(p, Place::Window(id) if self.get(*id).is_none());
        let gone: Vec<Place> = self.used.iter().filter(|p| gone(p)).cloned().collect();
        self.used.retain(|p| !gone.contains(p));
        for o in self.open.iter().rev() {
            let place = Place::Window(o.window.id);
            if !self.used.contains(&place) {
                self.used.insert(0, place);
            }
        }

        let was = self.front.clone();
        let there = was.as_ref().is_some_and(|w| self.shows(w.window.id));
        if !now.behind {
            self.away = !there;
            events.extend(new.map(Event::Opened));
            return events;
        }
        let active = self.open.iter().find(|o| o.window.activated).cloned();
        if let Some(was) = &was
            && !there
            && !self.away
            && new.is_none()
        {
            // What the compositor shows instead may be anything that was
            // behind it.
            let next = self.next(was);
            let shown = active.as_ref().map(|o| o.window.id);
            if next.is_none() || next != shown {
                events.push(next.map_or_else(
                    || Event::Nothing {
                        app: was.app.clone(),
                        minimized: self.get(was.window.id).is_some(),
                    },
                    Event::Next,
                ));
                return events;
            }
        }
        if let Some(o) = active {
            let same = was.is_some_and(|w| w.window.id == o.window.id && w.app == o.app);
            self.goes_to(o.window.id);
            if !same || now.front != Some(&o.app) {
                events.push(Event::Front(o));
            }
        }
        events
    }

    /// What a program has opened is its opener's once it is gone itself: Steam
    /// starts a game's own launcher, and that one the game.
    fn pass_on(&mut self, before: &[Open]) {
        let was: Vec<Open> = before.iter().chain(&self.front).cloned().collect();
        let here: Vec<String> = self.open.iter().map(|o| o.app.clone()).collect();
        for o in self.open.iter_mut().chain(&mut self.front) {
            for _ in 0..8 {
                let gone = |f: &&String| is_stranger(f) && !here.contains(f);
                let opener = o.from.as_ref().filter(gone);
                let Some(up) = opener.and_then(|f| was.iter().find(|o| o.app == *f)) else {
                    break;
                };
                o.from = up.from.clone();
            }
        }
    }

    /// Nobody knows what this window is called, and the app that was just
    /// started has no other one.
    fn must_be_of_the_new_app(
        &self,
        w: &Window,
        before: &[Open],
        all: &[Window],
        now: &Now,
    ) -> bool {
        let Some(app) = now.starting else {
            return false;
        };
        let there = |o: &Open| all.iter().any(|w| w.id == o.window.id);
        let has_one = before.iter().any(|o| o.app == app && there(o));
        !has_one
            && !asks(w)
            && w.parent.is_none()
            && !w.app_id.is_empty()
            && self.owner(w, all, now).is_none()
    }

    /// The app whose window this is.
    fn owner(&self, w: &Window, all: &[Window], now: &Now) -> Option<String> {
        // A dialog's is its window's.
        let mut w = w;
        for _ in 0..8 {
            let Some(up) = w.parent.and_then(|p| all.iter().find(|a| a.id == p)) else {
                break;
            };
            w = up;
        }
        // The one in front may be a player that has an app on Home, too.
        let front = now.apps.iter().filter(|a| Some(a.id.as_str()) == now.front);
        let known = front.chain(now.apps).find(|a| a.owns(w));
        let seen = || self.seen.iter().find(|(_, name)| *name == w.app_id);
        known
            .map(|a| a.id.clone())
            .or_else(|| seen().map(|(app, _)| app.clone()))
    }

    /// What would come if the window in front went.
    pub fn behind(&self) -> Option<u64> {
        self.next(self.front.as_ref()?)
    }

    /// What comes after this window: another one of its app, of the app it was
    /// opened from, or one that was opened from it and is on Home nowhere,
    /// whichever was in front last.
    fn next(&self, gone: &Open) -> Option<u64> {
        let related = |o: &&Open| {
            let opener = gone.from.as_ref() == Some(&o.app);
            let opened = is_stranger(&o.app) && o.from.as_ref() == Some(&gone.app);
            o.app == gone.app || opener || opened
        };
        self.ranked()
            .filter(|o| !o.window.minimized && o.window.id != gone.window.id)
            .find(related)
            .map(|o| o.window.id)
    }
}

/// Where this app was opened from: a game's launcher, or itself.
fn home_app(open: &[Open], app: &str) -> String {
    let mut app = app.to_string();
    for _ in 0..8 {
        let from = || {
            let o = open.iter().find(|o| o.app == app)?;
            o.from.clone()
        };
        match from() {
            Some(from) if is_stranger(&app) => app = from,
            _ => break,
        }
    }
    app
}

/// The windows and what is known about them, for all of CatosTV's threads.
#[derive(Default)]
pub struct Screen {
    windows: Option<Windows>,
    /// The last number of a window on an earlier connection.
    last_id: u64,
    pub desk: Desk,
}

impl Screen {
    /// Every window there is now. `None`: the compositor says nothing.
    pub fn windows(&mut self) -> Option<Vec<Window>> {
        if self.windows.is_none() {
            // They all have new numbers then.
            self.desk = Desk {
                seen: std::mem::take(&mut self.desk.seen),
                ..Desk::default()
            };
            self.windows = Windows::open(self.last_id).ok();
        }
        let windows = self.windows.as_mut()?;
        if windows.update().is_err() {
            self.lost();
            return None;
        }
        Some(windows.all())
    }

    /// The compositor is gone, or doesn't answer.
    fn lost(&mut self) {
        if let Some(windows) = self.windows.take() {
            self.last_id = windows.last_id();
        }
    }

    /// Something may have happened when this can be read.
    pub fn news(&self) -> Option<OwnedFd> {
        let windows = self.windows.as_ref()?;
        windows.as_fd().try_clone_to_owned().ok()
    }

    /// Put a window in front. `false`: it is gone.
    pub fn show(&mut self, id: u64) -> bool {
        self.desk.goes_to(id);
        self.act(id, Act::Show)
    }

    /// Do that to a window. `false`: it is gone.
    pub fn act(&mut self, id: u64, act: Act) -> bool {
        let Some(windows) = self.windows.as_mut() else {
            return false;
        };
        windows.act(id, act).unwrap_or_else(|_| {
            self.lost();
            false
        })
    }
}

/// A card in Recents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub place: Place,
    /// Where its app is on Home.
    pub entry: Option<usize>,
    pub name: String,
    /// The window's own title, where the name does not say which one it is.
    pub title: Option<String>,
    /// The app's id, or what [`stranger`] says.
    pub app: String,
    /// What the window calls its program, and its process if that is known.
    pub class: String,
    pub pid: Option<u32>,
    /// It is a program of its own. The app on Home it was opened from:
    pub from: Option<usize>,
    /// The programs of their own that were opened from this app.
    pub with: Vec<String>,
}

/// What Recents shows: every open window, and the apps that run without one,
/// the one used last first.
pub fn cards(open: &[Open], used: &[Place], apps: &[App], home: &[AppView]) -> Vec<Card> {
    let index = |app: &str| home.iter().position(|v| v.entry.id == app);
    // A player counts by itself while it is in front. It is its app's all the
    // same.
    let entry = |o: &Open| {
        let owners = || apps.iter().filter(|a| a.owns(&o.window));
        index(&o.app).or_else(|| owners().find_map(|a| index(&a.id)))
    };
    let hidden = |app: &str| apps.iter().any(|a| a.id == app && a.hidden);
    let dialog = |o: &Open| {
        let parent = |p: u64| open.iter().any(|o| o.window.id == p);
        o.window.parent.is_some_and(parent)
    };
    let seen = |o: &&Open| !dialog(o) && !hidden(&o.app) && !hidden(&home_app(open, &o.app));
    let title = |o: &Open| match o.window.title.trim() {
        "" => o.window.app_id.clone(),
        title => title.to_string(),
    };
    let player = |o: &Open| Source::from_window(&o.window.app_id).map(Source::label);

    // (the app it was opened from, its name)
    let own: Vec<(Option<usize>, String)> = open
        .iter()
        .filter(|o| seen(o) && entry(o).is_none())
        .map(|o| (index(&home_app(open, &o.app)), title(o)))
        .collect();
    let with = |i: usize| {
        let mut names: Vec<String> = Vec::new();
        for (_, name) in own.iter().filter(|(from, _)| *from == Some(i)) {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        names
    };
    let window = |o: &Open| {
        let app = entry(o);
        let name = app.map(|i| home[i].entry.name.as_str()).or(player(o));
        let alone = open.iter().filter(seen).filter(|x| entry(x) == app).count() == 1;
        Card {
            place: Place::Window(o.window.id),
            entry: app,
            name: name.map_or_else(|| title(o), str::to_string),
            title: name.filter(|_| app.is_none() || !alone).map(|_| title(o)),
            app: o.app.clone(),
            class: o.window.app_id.clone(),
            pid: o.pid,
            from: index(&home_app(open, &o.app)).filter(|_| app.is_none()),
            with: app.map(with).unwrap_or_default(),
        }
    };
    let app = |i: usize| Card {
        place: Place::App(home[i].entry.id.clone()),
        entry: Some(i),
        name: home[i].entry.name.clone(),
        title: None,
        app: home[i].entry.id.clone(),
        class: String::new(),
        pid: None,
        from: None,
        with: with(i),
    };
    let without = |i: usize| home[i].running && !open.iter().any(|o| entry(o) == Some(i));

    let mut all: Vec<Card> = used
        .iter()
        .filter_map(|place| match place {
            Place::Window(id) => open
                .iter()
                .filter(seen)
                .find(|o| o.window.id == *id)
                .map(window),
            Place::App(id) => index(id).filter(|i| without(*i)).map(app),
        })
        .collect();
    for i in (0..home.len()).filter(|i| without(*i)) {
        let card = app(i);
        if !all.contains(&card) {
            all.push(card);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::AppEntry;

    fn window(id: u64, app_id: &str) -> Window {
        Window {
            id,
            app_id: app_id.into(),
            title: format!("{app_id} {id}"),
            ..Window::default()
        }
    }

    fn in_front(mut w: Window) -> Window {
        w.activated = true;
        w
    }

    fn apps() -> Vec<App> {
        let app = |id: &str, names: &[&str]| App {
            id: id.into(),
            names: names.iter().map(|n| n.to_string()).collect(),
            ..App::default()
        };
        vec![
            app("modrinth", &["ModrinthApp"]),
            app("firefox", &["org.mozilla.firefox"]),
            app(
                "cattube",
                &["cattube-player", "io.github.coderastic.CatTube"],
            ),
            app("steam", &["steam"]),
            App {
                android: true,
                ..app("android-tv-plex", &[])
            },
            App {
                hidden: true,
                ..app("diary", &["org.gnome.Diary"])
            },
            app("cattube-player", &["cattube-player"]),
        ]
    }

    /// A desk on which `front` is in front, and the apps it knows.
    struct Tv {
        desk: Desk,
        apps: Vec<App>,
        behind: bool,
        front: Option<String>,
        starting: Option<String>,
    }

    impl Tv {
        fn new(all: &[Window], front: &str) -> Self {
            let mut tv = Self {
                desk: Desk::default(),
                apps: apps(),
                behind: true,
                front: Some(front.into()),
                starting: None,
            };
            tv.look(all);
            tv
        }

        /// A look, after which CatosTV knows what counts as in front.
        fn look(&mut self, all: &[Window]) -> Vec<Event> {
            let now = Now {
                behind: self.behind,
                apps: &self.apps,
                front: self.front.as_deref(),
                starting: self.starting.as_deref(),
            };
            let events = self.desk.look(all, &now);
            for e in &events {
                if let Event::Front(o) = e {
                    self.front = Some(o.app.clone());
                }
            }
            events
        }
    }

    impl Tv {
        fn window_of(&self, app: &str) -> Option<u64> {
            let known = self.apps.iter().find(|a| a.id == app).cloned();
            self.desk.window_of(&known.unwrap_or(App {
                id: app.into(),
                ..App::default()
            }))
        }
    }

    fn launcher() -> Window {
        window(1, "ModrinthApp")
    }

    fn game() -> Window {
        window(2, "Minecraft* 1.21.4")
    }

    fn front_app(events: &[Event]) -> Option<&str> {
        match events {
            [Event::Front(o)] => Some(&o.app),
            _ => None,
        }
    }

    #[test]
    fn a_game_out_of_a_launcher_is_in_front_by_itself() {
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        let events = tv.look(&[in_front(game()), launcher()]);
        assert_eq!(front_app(&events), Some("window:minecraft"));
        let front = tv.desk.front().unwrap();
        assert_eq!(front.window.id, 2);
        assert_eq!(front.from.as_deref(), Some("modrinth"));
        assert!(tv.look(&[in_front(game()), launcher()]).is_empty());
        // Quick settings come over it, and go again.
        tv.behind = false;
        assert!(tv.look(&[game(), launcher()]).is_empty());
        assert_eq!(tv.desk.front().unwrap().window.id, 2);
        // The launcher is another place to go to.
        assert_eq!(tv.window_of("modrinth"), Some(1));
        assert_eq!(tv.window_of("window:minecraft"), Some(2));
    }

    #[test]
    fn a_game_that_ends_leads_back_to_its_launcher() {
        let both = [in_front(game()), launcher()];
        let other = window(3, "org.mozilla.firefox");
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        tv.look(&both);
        // The compositor shows the launcher already …
        let events = tv.look(&[in_front(launcher())]);
        assert_eq!(front_app(&events), Some("modrinth"));
        // … or something else that was behind it.
        let mut tv = Tv::new(&[in_front(launcher()), other.clone()], "modrinth");
        tv.look(&[in_front(game()), launcher(), other.clone()]);
        let events = tv.look(&[in_front(other), launcher()]);
        assert_eq!(events, [Event::Next(1)]);
    }

    #[test]
    fn a_game_that_opens_its_window_anew_keeps_its_launcher() {
        // For full screen, say: first the one and then the other, or both
        // for a moment.
        let again = || window(3, "Minecraft* 1.21.4");
        let other = || window(4, "org.mozilla.firefox");
        let both = [in_front(again()), game(), launcher(), other()];
        let none = [launcher(), other()];
        for between in [&both[..], &none] {
            let mut tv = Tv::new(&[in_front(launcher()), other()], "modrinth");
            tv.look(&[in_front(game()), launcher(), other()]);
            tv.look(between);
            tv.look(&[in_front(again()), launcher(), other()]);
            assert_eq!(tv.desk.home_app("window:minecraft"), "modrinth");
            let events = tv.look(&[in_front(other()), launcher()]);
            assert_eq!(events, [Event::Next(1)]);
        }
    }

    #[test]
    fn a_game_with_a_launcher_of_its_own_leads_back_to_steam() {
        let steam = || window(1, "steam");
        let starter = || window(2, "red-alert-launcher");
        let game = || window(3, "Red Alert 2");
        let other = || window(4, "org.mozilla.firefox");
        let all = [in_front(game()), starter(), steam(), other()];
        let playing = [in_front(game()), steam(), other()];
        // The launcher goes once the game is there, in the same moment, or
        // with it.
        for looks in [&[&all[..], &playing][..], &[&playing], &[&all]] {
            let mut tv = Tv::new(&[in_front(steam()), other()], "steam");
            tv.look(&[in_front(starter()), steam(), other()]);
            for look in looks {
                tv.look(look);
            }
            assert_eq!(tv.desk.home_app("window:red-alert"), "steam");
            let events = tv.look(&[in_front(other()), steam()]);
            assert_eq!(events, [Event::Next(1)]);
        }
    }

    #[test]
    fn a_launcher_that_goes_leaves_its_game() {
        // Some hide as soon as the game is there, others are closed by hand.
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        tv.look(&[in_front(game()), launcher()]);
        let firefox = window(3, "org.mozilla.firefox");
        tv.look(&[in_front(launcher()), game(), firefox.clone()]);
        let events = tv.look(&[in_front(firefox.clone()), game()]);
        assert_eq!(events, [Event::Next(2)]);
        // What has a tile of its own is left where it is.
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        tv.look(&[in_front(firefox.clone()), launcher()]);
        tv.look(&[in_front(launcher()), firefox.clone()]);
        let events = tv.look(&[in_front(firefox)]);
        assert!(matches!(&events[..], [Event::Nothing { .. }]));
    }

    #[test]
    fn nobody_knows_where_the_first_windows_came_from() {
        // CatosTV was started anew with both of them open.
        let tv = Tv::new(&[in_front(launcher()), game()], "modrinth");
        assert!(tv.desk.open().iter().all(|o| o.from.is_none()));
        assert_eq!(tv.desk.home_app("window:minecraft"), "window:minecraft");
    }

    #[test]
    fn nothing_else_shows_when_the_last_window_goes() {
        let firefox = window(3, "org.mozilla.firefox");
        let mut tv = Tv::new(&[in_front(launcher()), firefox.clone()], "modrinth");
        let gone = |minimized| Event::Nothing {
            app: "modrinth".into(),
            minimized,
        };
        assert_eq!(tv.look(&[in_front(firefox.clone())]), [gone(false)]);
        // Until CatosTV has taken over.
        assert_eq!(tv.look(&[in_front(firefox.clone())]), [gone(false)]);
        tv.desk.away();
        let events = tv.look(&[in_front(firefox.clone())]);
        assert_eq!(front_app(&events), Some("firefox"));
        // Put away is the same, but it can be brought back.
        let mut tv = Tv::new(&[in_front(launcher()), firefox.clone()], "modrinth");
        let away = Window {
            minimized: true,
            ..launcher()
        };
        let events = tv.look(&[in_front(firefox), away]);
        assert_eq!(events, [gone(true)]);
        assert_eq!(tv.window_of("modrinth"), Some(1));
    }

    /// The window to go back to from Quick settings.
    fn back(tv: &Tv) -> Option<u64> {
        let app = tv.front.as_deref().unwrap();
        let known = tv.apps.iter().find(|a| a.id == app).cloned();
        tv.desk.back_to(&known.unwrap_or(App {
            id: app.into(),
            ..App::default()
        }))
    }

    #[test]
    fn quick_settings_lead_back_to_the_window_they_came_over() {
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        tv.look(&[in_front(game()), launcher()]);
        tv.behind = false;
        tv.look(&[game(), launcher()]);
        assert_eq!(back(&tv), Some(2));
        // The game ends meanwhile: its launcher, and nobody hurries.
        assert!(tv.look(&[launcher()]).is_empty());
        assert_eq!(back(&tv), Some(1));
        tv.behind = true;
        assert!(tv.look(&[launcher()]).is_empty());
        // Some games put themselves away when they lose the keys.
        let mut tv = Tv::new(&[in_front(game())], "window:minecraft");
        tv.behind = false;
        let away = Window {
            minimized: true,
            ..game()
        };
        tv.look(std::slice::from_ref(&away));
        assert_eq!(back(&tv), Some(2));
        tv.behind = true;
        assert!(tv.look(&[away]).is_empty(), "it is on its way back");
        tv.desk.goes_to(2);
        tv.look(&[in_front(game())]);
        assert_eq!(tv.look(&[]).len(), 1, "now it is gone for good");
    }

    #[test]
    fn what_has_been_gone_for_long_does_not_matter() {
        let firefox = window(3, "org.mozilla.firefox");
        let mut tv = Tv::new(&[in_front(game()), firefox.clone()], "window:minecraft");
        tv.behind = false;
        tv.look(std::slice::from_ref(&firefox));
        // Something else brings a window to the front (`catostv-ctl raise`).
        tv.behind = true;
        let events = tv.look(&[in_front(firefox)]);
        assert_eq!(front_app(&events), Some("firefox"));
    }

    #[test]
    fn a_window_leads_back_to_the_app_it_was_opened_from() {
        // A link in the launcher opens another window of a browser that is
        // open already, and the compositor has its own idea of what is next.
        let old = window(3, "org.mozilla.firefox");
        let page = window(4, "org.mozilla.firefox");
        let mut tv = Tv::new(&[in_front(launcher()), old.clone()], "modrinth");
        tv.look(&[in_front(page), launcher(), old.clone()]);
        let events = tv.look(&[in_front(old), launcher()]);
        assert_eq!(events, [Event::Next(1)]);
        // A second window of its own leads back to the first.
        let (one, two) = (window(5, "steam"), window(6, "steam"));
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        tv.look(&[in_front(one.clone()), launcher()]);
        tv.look(&[in_front(two), one.clone(), launcher()]);
        let events = tv.look(&[in_front(launcher()), one]);
        assert_eq!(events, [Event::Next(5)]);
    }

    #[test]
    fn a_program_started_by_an_app_counts_as_it_for_the_remote() {
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        tv.look(&[in_front(game()), launcher()]);
        tv.look(&[in_front(window(5, "crash-report")), game(), launcher()]);
        let home = |app: &str| tv.desk.home_app(app);
        assert_eq!(home("window:crash-report"), "modrinth");
        assert_eq!(home("window:minecraft"), "modrinth");
        assert_eq!(home("modrinth"), "modrinth");
        assert_eq!(home("window:unknown"), "window:unknown");
    }

    #[test]
    fn a_window_that_opens_in_the_place_of_another_is_simply_there() {
        let first = window(1, "steam");
        let mut tv = Tv::new(&[in_front(first)], "steam");
        let events = tv.look(&[in_front(window(2, "steam"))]);
        assert!(matches!(&events[..], [Event::Front(o)] if o.window.id == 2));
    }

    #[test]
    fn a_new_window_takes_the_screen_from_catostv_only_once() {
        let mut tv = Tv::new(&[launcher()], "modrinth");
        tv.behind = false;
        assert!(tv.look(&[launcher()]).is_empty(), "nothing new");
        assert_eq!(tv.look(&[game(), launcher()]), [Event::Opened(2)]);
        assert!(tv.look(&[game(), launcher()]).is_empty());
        // With an app in front the compositor shows it by itself.
        tv.behind = true;
        let third = in_front(window(4, "org.mozilla.firefox"));
        let events = tv.look(&[third, game(), launcher()]);
        assert_eq!(front_app(&events), Some("firefox"));
        // CatosTV's own window and Android's are none of this.
        tv.behind = false;
        let all = [
            window(5, SHELL),
            window(6, "waydroid.com.plex"),
            window(7, "Waydroid"),
            Window {
                id: 8,
                ..Window::default()
            },
        ];
        assert!(tv.look(&all).is_empty());
        assert!(tv.desk.open().is_empty());
    }

    #[test]
    fn an_app_that_calls_its_window_something_else_is_recognised() {
        let started = || {
            let mut tv = Tv::new(&[], "kodi");
            tv.starting = tv.front.clone();
            tv.behind = false;
            tv
        };
        let app = |tv: &Tv| tv.desk.open()[0].app.clone();
        let mut tv = started();
        // What asks something is not it.
        assert_eq!(tv.look(&[window(1, "zenity")]), [Event::Opened(1)]);
        assert_eq!((app(&tv).as_str(), tv.desk.seen.len()), ("kodi", 0));
        assert_eq!(tv.look(&[window(2, "KodiSplash")]), [Event::Opened(2)]);
        assert_eq!(app(&tv), "kodi");
        // The first window makes room for another one.
        assert_eq!(tv.look(&[window(3, "Kodi")]), [Event::Opened(3)]);
        assert_eq!(app(&tv), "kodi");
        // With its window there, one of another name is not.
        tv.look(&[window(4, "retroarch"), window(3, "Kodi")]);
        assert_eq!(app(&tv), "window:retroarch");
        assert_eq!(tv.desk.open()[0].from.as_deref(), Some("kodi"));
        // It is remembered: one more of them, long after the start.
        tv.starting = None;
        tv.look(&[window(5, "Kodi"), window(3, "Kodi")]);
        assert_eq!(app(&tv), "kodi");
        // A window that is known is no help.
        let mut tv = started();
        tv.look(&[window(1, "steam")]);
        assert_eq!((app(&tv).as_str(), tv.desk.seen.len()), ("steam", 0));
    }

    #[test]
    fn a_dialog_counts_as_its_window() {
        let firefox = window(3, "org.mozilla.firefox");
        let mut tv = Tv::new(&[in_front(firefox.clone())], "firefox");
        let mut ask = in_front(window(2, "xdg-desktop-portal-gtk"));
        assert!(
            matches!(&tv.look(&[ask.clone(), firefox.clone()])[..], [Event::Front(o)] if o.app == "firefox" && o.from.is_none())
        );
        // … also when another app is in front by now.
        ask.parent = Some(3);
        let mut tv = Tv::new(&[in_front(launcher()), firefox.clone()], "modrinth");
        let events = tv.look(&[ask, launcher(), firefox]);
        assert_eq!(front_app(&events), Some("firefox"));
    }

    #[test]
    fn a_player_goes_by_the_name_it_was_opened_by() {
        let player = in_front(window(2, "cattube-player"));
        let list = window(1, "io.github.coderastic.CatTube");
        let mut tv = Tv::new(&[], "cattube-player");
        tv.look(std::slice::from_ref(&player));
        assert_eq!(tv.front.as_deref(), Some("cattube-player"));
        let mut tv = Tv::new(&[in_front(list.clone())], "cattube");
        tv.look(&[player, list.clone()]);
        assert_eq!(tv.front.as_deref(), Some("cattube"));
        // Back in the app, the video it plays comes before its list.
        tv.behind = false;
        tv.look(&[list, window(2, "cattube-player")]);
        assert_eq!(tv.window_of("cattube"), Some(2));
    }

    #[test]
    fn an_app_is_known_by_what_it_calls_its_windows() {
        let app = |command: &str, source: AppSource| AppEntry {
            id: "web-youtube".into(),
            command: command.into(),
            source,
            ..home()[0].entry.clone()
        };
        let flatpak = |app_id: &str| AppSource::Flatpak {
            app_id: app_id.into(),
        };
        let steam = app("", flatpak("com.valvesoftware.Steam"));
        assert_eq!(names(&steam, None), ["com.valvesoftware.Steam", "Steam"]);
        let vlc = app("", flatpak("org.videolan.VLC"));
        assert_eq!(names(&vlc, Some("vlc")), ["org.videolan.VLC", "vlc"]);
        let own = |command: &str| names(&app(command, AppSource::Configured), None);
        let tube = ["cattube-player", "io.github.coderastic.CatTube"];
        assert_eq!(own("/usr/bin/cattube --tv"), tube);
        assert_eq!(own("kodi"), ["kodi-player", "kodi"]);
        assert_eq!(own(FIN_COMMAND), ["catfyn-player"]);
        assert_eq!(own(FILES_COMMAND), ["catostv-files-player"]);
        assert!(own("").is_empty());
        let site = AppSource::Website {
            service: "youtube".into(),
        };
        assert_eq!(names(&app("firefox", site), None), ["web-youtube"]);
        let android = AppSource::Android {
            package: "com.plex".into(),
        };
        assert!(names(&app("", android), None).is_empty());
    }

    #[test]
    fn strangers_have_a_name_that_lasts() {
        let name = |app_id: &str, title: &str| {
            stranger(&Window {
                app_id: app_id.into(),
                title: title.into(),
                ..Window::default()
            })
        };
        assert_eq!(name("Minecraft* 1.21.4", "x"), "window:minecraft");
        assert_eq!(name("Minecraft 1.20", "x"), "window:minecraft");
        assert_eq!(name("steam_app_480", "Spacewar"), "window:steam_app_480");
        assert_eq!(name("", "Red Alert 2"), "window:red-alert");
        assert_eq!(name("2048", ""), "window:2048");
        assert_eq!(name("a on\nb = c", ""), "window:a-on-b--c");
        assert!(is_stranger(&name("x", "")) && !is_stranger("org.videolan.VLC"));
    }

    fn home() -> Vec<AppView> {
        let app = |id: &str, name: &str, running: bool| AppView {
            entry: AppEntry {
                id: id.into(),
                name: name.into(),
                subtitle: String::new(),
                icon: String::new(),
                accent: String::new(),
                command: id.into(),
                singleton: true,
                icon_path: None,
                source: Default::default(),
            },
            installed: true,
            running,
        };
        vec![
            app("steam", "Steam", true),
            app("firefox", "Firefox", true),
            app("android-tv-plex", "Plex", true),
            app("modrinth", "Modrinth App", true),
            app("kodi", "Kodi", false),
            app("cattube", "CatTube", false),
        ]
    }

    /// (name, title, place) of every card.
    fn shown(desk: &Desk) -> Vec<(String, Option<String>, Place)> {
        let all = cards(desk.open(), desk.used(), &apps(), &home());
        all.into_iter()
            .map(|c| (c.name, c.title, c.place))
            .collect()
    }

    #[test]
    fn recents_shows_every_window_and_every_app_without_one() {
        let firefox = window(3, "org.mozilla.firefox");
        let mut tv = Tv::new(&[in_front(firefox.clone())], "firefox");
        tv.desk.android("android-tv-plex");
        tv.look(&[in_front(launcher()), firefox.clone()]);
        tv.look(&[in_front(game()), launcher(), firefox.clone()]);
        let app = |id: &str| Place::App(id.into());
        assert_eq!(
            shown(&tv.desk),
            [
                ("Minecraft* 1.21.4 2".into(), None, Place::Window(2)),
                ("Modrinth App".into(), None, Place::Window(1)),
                ("Plex".into(), None, app("android-tv-plex")),
                ("Firefox".into(), None, Place::Window(3)),
                // In the tray: it runs, and has no window.
                ("Steam".into(), None, app("steam")),
            ]
        );
        // Two windows of one app: their titles say which is which. A dialog
        // is part of its window.
        let second = window(5, "org.mozilla.firefox");
        let dialog = Window {
            parent: Some(5),
            ..window(6, "org.mozilla.firefox")
        };
        tv.look(&[in_front(dialog), second, game(), launcher(), firefox]);
        let all = shown(&tv.desk);
        assert_eq!(all.len(), 6);
        let title = |id: u64| {
            let card = all.iter().find(|(_, _, p)| *p == Place::Window(id));
            card.map(|(name, title, _)| (name.as_str(), title.as_deref()))
        };
        let firefox = |t| Some(("Firefox", Some(t)));
        assert_eq!(title(5), firefox("org.mozilla.firefox 5"));
        assert_eq!(title(3), firefox("org.mozilla.firefox 3"));
        assert_eq!(title(6), None);
    }

    fn all_cards(desk: &Desk) -> Vec<Card> {
        cards(desk.open(), desk.used(), &apps(), &home())
    }

    fn named<'a>(all: &'a [Card], name: &str) -> &'a Card {
        let card = all.iter().find(|c| c.name.starts_with(name));
        card.unwrap_or_else(|| panic!("no {name} in {all:?}"))
    }

    #[test]
    fn a_launcher_takes_its_game_along() {
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        tv.look(&[in_front(game()), launcher()]);
        // The game has opened something, too.
        let editor = window(3, "world-editor");
        tv.look(&[in_front(editor.clone()), game(), launcher()]);
        // (A second one with the same title is no news.)
        let again = Window {
            id: 4,
            ..editor.clone()
        };
        tv.look(&[in_front(again), game(), editor, launcher()]);
        let all = all_cards(&tv.desk);
        let launcher = named(&all, "Modrinth");
        assert_eq!(launcher.with.len(), 2, "{:?}", launcher.with);
        assert_eq!(named(&all, "Minecraft").from, launcher.entry);
        assert_eq!(named(&all, "world-editor").from, launcher.entry);
        assert!(named(&all, "Minecraft").with.is_empty());
        assert!(named(&all, "Steam").with.is_empty());
    }

    #[test]
    fn a_player_is_a_part_of_its_app() {
        // In front it counts by itself …
        let film = |id| in_front(window(id, "cattube-player"));
        let mut tv = Tv::new(&[film(1)], "cattube-player");
        let all = all_cards(&tv.desk);
        let card = named(&all, "CatTube");
        assert_eq!((card.entry, &card.title), (Some(5), &None));
        // Next to its app's own window it says which one it is.
        let page = window(7, "io.github.coderastic.CatTube");
        tv.look(&[film(1), page.clone()]);
        let all = all_cards(&tv.desk);
        let titles: Vec<_> = all
            .iter()
            .filter(|c| c.entry == Some(5))
            .filter_map(|c| c.title.as_deref())
            .collect();
        let both = ["cattube-player 1", "io.github.coderastic.CatTube 7"];
        assert_eq!(titles, both);
        // … and what is cast to the TV has no app.
        let mut cast = in_front(window(2, "tv.catostv.cast"));
        cast.title = "A film".into();
        tv.look(&[cast, window(1, "cattube-player")]);
        let all = all_cards(&tv.desk);
        let card = named(&all, Source::Cast.label());
        assert_eq!((card.entry, card.title.as_deref()), (None, Some("A film")));
    }

    #[test]
    fn what_the_x_server_says_stays_with_the_window() {
        let x = |class: &str, title: &str, pid| x11::Window {
            class: class.into(),
            title: title.into(),
            pid: Some(pid),
            ..x11::Window::default()
        };
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        assert!(tv.desk.asks());
        assert!(tv.desk.hears(&[]).is_empty());
        // The game comes, and gets its title a moment later.
        let mut early = in_front(game());
        early.title.clear();
        tv.look(&[early, launcher()]);
        let says = [x("Minecraft* 1.21.4", "Minecraft* 1.21.4 2", 4711)];
        assert!(tv.desk.hears(&says).is_empty());
        tv.look(&[in_front(game()), launcher()]);
        assert_eq!(tv.desk.hears(&says), [(2, says[0].clone())]);
        // It says it once. The title may change after that.
        let mut playing = in_front(game());
        playing.title = "Minecraft* 1.21.4 - Singleplayer".into();
        tv.look(&[playing, launcher()]);
        assert!(tv.desk.hears(&says).is_empty());
        assert_eq!(named(&all_cards(&tv.desk), "Minecraft").pid, Some(4711));
        // The launcher is no X11 program. Nobody asks for ever.
        for _ in 0..ASKS {
            tv.desk.hears(&says);
        }
        assert!(!tv.desk.asks());
        assert_eq!(named(&all_cards(&tv.desk), "Modrinth").pid, None);
    }

    #[test]
    fn a_picture_of_the_screen_belongs_to_a_card() {
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        let front = |tv: &Tv| tv.desk.front_card(&tv.apps);
        assert_eq!(front(&tv), Some(Place::Window(1)));
        let dialog = Window {
            parent: Some(1),
            ..window(5, "ModrinthApp")
        };
        tv.look(&[in_front(dialog), launcher()]);
        assert_eq!(front(&tv), Some(Place::Window(1)));
        tv.look(&[in_front(game()), launcher()]);
        assert_eq!(front(&tv), Some(Place::Window(2)));
    }

    #[test]
    fn recents_keeps_hidden_apps_to_itself() {
        let diary = in_front(window(1, "org.gnome.Diary"));
        let mut tv = Tv::new(std::slice::from_ref(&diary), "diary");
        assert_eq!(tv.desk.front_card(&tv.apps), None);
        let viewer = window(2, "secret-viewer");
        tv.look(&[in_front(viewer.clone()), diary.clone()]);
        assert_eq!(tv.desk.front_card(&tv.apps), None);
        // What that one opens is no secret less, even when it goes.
        let picture = in_front(window(3, "secret-picture"));
        tv.look(&[picture.clone(), viewer, diary.clone()]);
        tv.look(&[picture, diary]);
        assert_eq!(tv.desk.front_card(&tv.apps), None);
        let all = shown(&tv.desk);
        assert!(
            all.iter().all(|(_, _, p)| matches!(p, Place::App(_))),
            "{all:?}"
        );
    }

    #[test]
    fn a_closed_window_leaves_recents() {
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        tv.look(&[in_front(game()), launcher()]);
        tv.behind = false;
        tv.look(&[launcher()]);
        assert!(!tv.desk.used().contains(&Place::Window(2)));
        assert_eq!(shown(&tv.desk)[0].2, Place::Window(1));
    }
}
