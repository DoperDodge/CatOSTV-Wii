//! The App desktop: which window is in front there, which app it counts as,
//! and which one comes next when it goes.
//!
//! In front is a window, not an app. A launcher and the game it started are
//! both there, one behind the other, and only one of them is an app on Home.
//! The other one is a *stranger*: it has a name of its own to keep its
//! choices under ([`stranger`]), its own card in Recents, and knows which app
//! it was opened from, which is where it leads back to.
//!
//! A program's own window fills the TV. Dialogs, and windows that are made for
//! one size, keep theirs. Behind a small one stands a large one of its app, or
//! nothing ([`Desk::under`]): never the app that happens to be open, too.
//!
//! The picture of an old game is made for one size, too, and is to be as large
//! as the TV all the same. Its window keeps its size, and the display it is on
//! is drawn larger as long as it is in front ([`Desk::picture`]).
//!
//! Android is not part of this: all its apps show in one window, and which of
//! them is in front only Android knows.

use crate::apps::{AppEntry, AppSource, FILES_COMMAND, FIN_COMMAND};
use crate::cattube;
use crate::display;
use crate::playback::Source;
use crate::settings::AppView;
use crate::toplevel::matches;
use crate::windows::{Act, Window, Windows};
use crate::x11::{self, Area};
use crate::zoom::{Picture, Zoom};
use std::os::fd::{AsFd, OwnedFd};
use std::time::{Duration, Instant};

/// CatosTV's own window.
pub const SHELL: &str = "catostv-shell";

/// Windows that ask something for the app in front (which file to open, may
/// it do that): they count as that app's.
const ASKING: [&str; 6] = [
    "xdg-desktop-portal*",
    "org.freedesktop.impl.portal.*",
    "zenity",
    "kdialog",
    "org.kde.kdialog",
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
    // "com.valvesoftware.Steam" calls its window "steam".
    if let Some(id) = app.flatpak() {
        let class = class.or_else(|| id.rsplit('.').next());
        return [Some(id.as_str()), class]
            .into_iter()
            .flatten()
            .map(String::from)
            .collect();
    }
    match &app.source {
        AppSource::Android { .. } | AppSource::Flatpak { .. } => vec![],
        AppSource::Website { .. } => vec![app.id.clone()],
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

fn fills(window: &Window) -> bool {
    window.maximized || window.fullscreen
}

/// What an X11 window still needs. The compositor's rules see what it says it
/// is, which old programs don't, and not that it is made for one size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// The whole TV.
    Fill,
    /// Its own size, and this place.
    Own(Option<Area>),
}

/// Room for the title above a small window: as high as in CatosTV's theme for
/// the compositor.
pub const TITLE: i32 = 49;

/// `None`: it is right as it is.
pub fn fit(w: &Window, x: &x11::Window) -> Option<Fit> {
    let splash = x.kind == Some(x11::Kind::Splash);
    let small = x.belongs || x.fixed.is_some() || splash || x.kind == Some(x11::Kind::Dialog);
    if w.fullscreen {
        return None;
    }
    if x.kind == Some(x11::Kind::Aside) {
        return w.maximized.then_some(Fit::Own(None));
    }
    if !small {
        return (!w.maximized).then_some(Fit::Fill);
    }
    let Some(size) = x.fixed.or((!w.maximized).then_some((x.at.w, x.at.h))) else {
        return Some(Fit::Own(None));
    };
    let tv = x.screen;
    // A game without a frame around it, or there is no room for it.
    if size == (tv.w, tv.h) {
        return (!w.maximized).then_some(Fit::Fill);
    }
    if size.0 > tv.w || size.1 > tv.h {
        return None;
    }
    middle(w, x, size, tv)
}

/// This size, in the middle of the TV, with its title if there is room for it.
fn middle(w: &Window, x: &x11::Window, (wide, high): (i32, i32), tv: Area) -> Option<Fit> {
    let splash = x.kind == Some(x11::Kind::Splash);
    let title = if x.titled && !splash && high + TITLE <= tv.h {
        TITLE
    } else {
        0
    };
    let at = Area {
        x: tv.x + (tv.w - wide) / 2,
        y: tv.y + (tv.h - high + title) / 2,
        w: wide,
        h: high,
    };
    let near = |a: i32, b: i32| (a - b).abs() < 3;
    let there =
        near(x.at.x, at.x) && near(x.at.y, at.y) && near(x.at.w, wide) && near(x.at.h, high);
    (w.maximized || !there).then_some(Fit::Own(Some(at)))
}

/// A game's picture has the shape of a display, and is not smaller than they
/// were. A box with settings may have any size.
fn is_picture((w, h): (i32, i32)) -> bool {
    let like = |(a, b): (i32, i32)| (w * b - h * a).abs() * 50 <= h * a;
    w >= 640 && h >= 400 && [(4, 3), (5, 4), (16, 10), (16, 9)].into_iter().any(like)
}

/// How large a window is by itself, and how large its display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sizes {
    own: (i32, i32),
    display: (i32, i32),
}

impl Sizes {
    /// The window has changed because its display has: by about as much, or
    /// only a little, where the compositor holds on to its size and it takes
    /// itself for larger than the TV.
    fn gives_way(was: Self, is: Self) -> bool {
        let part = |is: i32, was: i32| is as f32 / was.max(1) as f32;
        let (w, h) = (part(is.own.0, was.own.0), part(is.own.1, was.own.1));
        let about = |n: f32| (w - n).abs() < 0.04 && (h - n).abs() < 0.04;
        is.own != was.own && (about(1.0) || about(part(is.display.1, was.display.1)))
    }
}

/// What has to be behind a small window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Under {
    Window(u64),
    /// Nothing of its own: a plain screen.
    Plain,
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
    /// What the X server has said about it last ([`Desk::hears`]), and its
    /// process if that is known there.
    x11: Option<x11::Window>,
    /// … before the display was drawn in another size.
    before: Option<Sizes>,
    /// … for the first time.
    heard: Option<Instant>,
    pub pid: Option<u32>,
    /// A game's, by its name or by what it has done.
    game: bool,
    /// So much may still be asked of it: some have a will of their own.
    patience: u8,
    /// A message in the corner, a box with tools: nobody has to look at it.
    pub aside: bool,
    /// The first one of an app that was just started: that one has to be
    /// looked at, whatever it is.
    first: bool,
    /// So often the X server was asked about it.
    asked: u8,
}

/// Most windows are none of the X server's, and a new one may still be
/// getting its title: so often it is asked about one.
const ASKS: u8 = 8;

/// So often a window is put in its place. Taking it out of full screen counts
/// for more: the two of them would be seen arguing.
const PATIENCE: u8 = 60;
const LEAVES: u8 = 20;

/// Many games open a small window before they go full screen, and take the TV
/// for as large as it is then: so long it stays as it is.
const YOUNG: Duration = Duration::from_millis(1500);

/// So long after the display was set to another size a window may have changed
/// because of that.
const CHANGES: Duration = Duration::from_secs(2);
/// … and by then it has.
const ANSWERS: Duration = Duration::from_millis(500);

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
    /// … not yet, but it has lost the keys: one is coming.
    pub leaving: bool,
    pub apps: &'a [App],
    /// What counts as the app in front.
    pub front: Option<&'a str>,
    /// An app that was started a moment ago.
    pub starting: Option<&'a str>,
    /// A hidden one that was started before that, and has no window yet.
    pub overtaken: Option<&'a str>,
}

/// What follows from a look at the windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A new window while CatosTV is in front: go there ([`Desk::sift`]).
    Opened(u64),
    /// Another window is in front, or it counts as another app now.
    Front(Box<Open>),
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
    /// The apps that have called a window what they should: with them there is
    /// nothing to guess.
    named: Vec<String>,
    /// The first look only says what there is.
    looked: bool,
    /// What was chosen for a game or another X11 program (by [`stranger`]):
    /// its picture as large as the TV, or not.
    larger: Vec<(String, bool)>,
    /// Those that keep their share of the display, as the games of Proton 11
    /// do. To draw the display larger makes them no larger.
    steady: Vec<String>,
}

impl Open {
    fn is_young(&self) -> bool {
        self.heard.is_some_and(|at| at.elapsed() < YOUNG)
    }

    /// The size of what it shows, if that is to be as large as the TV.
    /// `chosen`: somebody has said so, or the opposite.
    fn picture(&self, chosen: Option<bool>) -> Option<(i32, i32)> {
        let x = self.x11.as_ref().filter(|x| !x.belongs)?;
        let none = matches!(x.kind, Some(x11::Kind::Aside | x11::Kind::Splash));
        if none || chosen == Some(false) {
            return None;
        }
        // It believes that the TV has the resolution it has asked for.
        if x.switched.is_some() || self.window.fullscreen {
            return x.switched;
        }
        if self.is_young() {
            return None;
        }
        match chosen {
            Some(_) => x
                .fixed
                .or((!fills(&self.window)).then_some((x.at.w, x.at.h))),
            // (With Windows' games it may go wrong: somebody has to ask for it.)
            None => x
                .fixed
                .filter(|size| self.game && !x11::is_wines(&x.class) && is_picture(*size)),
        }
    }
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
        (!o.aside && !apps.iter().any(hidden)).then_some(Place::Window(o.window.id))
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
        let mine = |o: &&Open| !o.aside && (o.app == app.id || app.owns(&o.window));
        let player = |o: &&Open| o.window.app_id.ends_with("-player");
        // Its large window, after a picture with another name.
        let may_be_its = |o: &&Open| {
            let opened = is_stranger(&o.app) && o.from.as_ref() == Some(&app.id);
            opened && !o.aside && !self.named.contains(&app.id)
        };
        let all = || self.ranked().filter(mine);
        all()
            .find(player)
            .or_else(|| all().find(|o| !o.window.minimized))
            .or_else(|| all().next())
            .or_else(|| self.ranked().find(may_be_its))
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
    /// known from now on, and with it what they need ([`Self::needs`]).
    pub fn hears(&mut self, all: &[x11::Window]) -> Vec<u64> {
        // Both lists are in the order in which the windows came. Of those with
        // the same name the last one here is the last one there.
        let name = |o: &Open| (o.window.app_id.clone(), o.window.title.clone());
        let known = self.open.iter().filter_map(|o| o.x11.as_ref());
        let known: Vec<u32> = known.map(|x| x.id).collect();
        let waits = self.open.iter().filter(|o| o.asked < ASKS);
        let waits: Vec<_> = waits.map(|o| (o.window.id, name(o))).collect();
        let mut found = Vec::new();
        for o in self.open.iter_mut().filter(|o| o.asked < ASKS) {
            o.asked += 1;
            let same = || waits.iter().filter(|(_, n)| *n == name(o));
            let later = same().filter(|(id, _)| *id > o.window.id).count();
            let is = |x: &&x11::Window| {
                let new = !known.contains(&x.id);
                new && (&x.class, &x.title) == (&o.window.app_id, &o.window.title)
            };
            let all = || all.iter().rev().filter(is);
            // (One of them may be on one of the lists only, for a moment.)
            if all().count() != same().count() && o.asked < ASKS {
                continue;
            }
            if let Some(x) = all().nth(later) {
                o.asked = ASKS;
                o.pid = x.pid;
                found.push((o.window.id, x.clone()));
            }
        }
        let ids = found.iter().map(|(id, _)| *id).collect();
        for (id, x) in found {
            if let Some(app) = &x.app {
                self.was_opened_by(id, app);
            }
            if let Some(o) = self.open.iter_mut().find(|o| o.window.id == id) {
                o.heard = Some(Instant::now());
                o.aside = x.kind == Some(x11::Kind::Aside) && !o.first;
            }
            self.sees(id, x, false);
        }
        ids
    }

    /// What it says about one of them now. `fresh`: its display has only just
    /// been set to another size. Its name ([`stranger`]), if it turns out that
    /// it can't be made larger that way.
    pub fn sees(&mut self, id: u64, x: x11::Window, fresh: bool) -> Option<String> {
        let o = self.open.iter_mut().find(|o| o.window.id == id)?;
        o.game |= x.game || x.switched.is_some();
        if x.switched.is_some() {
            // It is full screen already.
            o.heard = None;
        }
        let own = (!fills(&o.window)).then_some((x.at.w, x.at.h));
        let display = (x.screen.w, x.screen.h);
        let is = x.fixed.or(own).map(|own| Sizes { own, display });
        let wines = x11::is_wines(&x.class);
        o.x11 = Some(x);
        let (Some(was), Some(is), true) = (o.before, is, fresh) else {
            o.before = is;
            return None;
        };
        let name = stranger(&o.window);
        let new = wines && Sizes::gives_way(was, is) && !self.steady.contains(&name);
        new.then(|| {
            self.steady.push(name.clone());
            name
        })
    }

    /// The window in front and its number on the X server, if it has to be
    /// looked at again and again: games change their picture.
    pub fn watched(&self) -> Option<(u64, u32)> {
        let o = self.open.iter().find(|o| o.window.activated)?;
        let x = o.x11.as_ref()?;
        let may = o.game || o.window.fullscreen || self.chosen(o) == Some(true);
        may.then_some((o.window.id, x.id))
    }

    /// Whether what this window shows is as large as the TV, if that can be
    /// chosen for it. (Steam's own windows are made for every size.)
    pub fn is_larger(&self, id: u64) -> Option<bool> {
        let o = self.get(id)?;
        let x = o.x11.as_ref()?;
        let steam = x.class.eq_ignore_ascii_case("steam");
        let fills = o.window.fullscreen && x.switched.is_none();
        let chosen = self.chosen(o);
        let is = o.picture(chosen).is_some() || chosen == Some(true);
        (!x.belongs && !o.aside && !steam && !fills && !self.is_steady(o)).then_some(is)
    }

    /// A program that changes its windows with the display.
    fn may_change(&self, id: u64) -> bool {
        let x = self.get(id).and_then(|o| o.x11.as_ref());
        x.is_some_and(|x| x11::is_wines(&x.class))
    }

    fn is_steady(&self, o: &Open) -> bool {
        self.steady.contains(&stranger(&o.window))
    }

    fn chosen(&self, o: &Open) -> Option<bool> {
        if self.is_steady(o) {
            return Some(false);
        }
        let name = stranger(&o.window);
        let choice = self.larger.iter().find(|(of, _)| *of == name)?;
        Some(choice.1)
    }

    /// What was chosen ([`crate::prefs::Prefs::larger`]).
    pub fn choose(&mut self, larger: &[(String, bool)]) {
        self.larger = larger.to_vec();
        for o in &mut self.open {
            o.patience = PATIENCE;
        }
    }

    /// What is to be as large as its display while this window is in front:
    /// its own picture, or that of the game it belongs to.
    pub fn picture(&self, id: u64) -> Option<Picture> {
        let it = self.get(id)?;
        let own = |o: &Open| {
            let (w, h) = o.picture(self.chosen(o))?;
            let screen = o.x11.as_ref()?.screen;
            let display = (screen.x, screen.y);
            Some(Picture { w, h, display })
        };
        let game = |o: &&Open| {
            let of = [Some(&it.app), it.from.as_ref()].contains(&Some(&o.app));
            of && !fills(&it.window) && !o.window.minimized
        };
        own(it).or_else(|| self.ranked().filter(game).find_map(own))
    }

    /// What an X11 window needs now. `tv`: the display it is on has this size
    /// for it, whatever the X server has heard. `None`: it is right as it is,
    /// or does what it wants.
    pub fn needs(&mut self, id: u64, tv: Option<Area>) -> Option<Fit> {
        let o = self.get(id)?;
        let fit = self.need(o, tv)?;
        let argues = o.window.fullscreen || self.size_before(o).is_some();
        let costs = if argues { LEAVES } else { 1 };
        let o = self.open.iter_mut().find(|o| o.window.id == id)?;
        o.patience = o.patience.checked_sub(costs)?;
        Some(fit)
    }

    fn need(&self, o: &Open, tv: Option<Area>) -> Option<Fit> {
        let x = o.x11.as_ref()?;
        let chosen = self.chosen(o);
        let picture = o.picture(chosen);
        // (Full screen it is as large as the TV already.)
        if o.window.fullscreen {
            return picture.is_some().then_some(Fit::Own(None));
        }
        // Its own size shows only when it is no longer as large as the TV.
        let hides = chosen == Some(true) && !x.belongs && !o.is_young();
        match picture {
            Some(size) => middle(&o.window, x, size, tv.unwrap_or(x.screen)),
            None if hides => o.window.maximized.then_some(Fit::Own(None)),
            None => match self.size_before(o) {
                Some(size) => middle(&o.window, x, size, x.screen),
                None => fit(&o.window, x),
            },
        }
    }

    /// The size it had, if it has lost that because it was to be larger.
    fn size_before(&self, o: &Open) -> Option<(i32, i32)> {
        let (x, was) = (o.x11.as_ref()?, o.before?);
        let back = was.display == (x.screen.w, x.screen.h);
        let lost = self.is_steady(o) && back && x.fixed.is_some_and(|size| size != was.own);
        lost.then_some(was.own)
    }

    /// The process of this window was started by this app. That counts for
    /// more than what was in front when it came, or a guess.
    fn was_opened_by(&mut self, id: u64, app: &str) {
        let Some(o) = self.get(id).cloned() else {
            return;
        };
        let name = &o.window.app_id;
        let guess = (o.app.clone(), name.clone());
        let asks = asks(&o.window);
        let guessed = asks || name.is_empty() || self.seen.contains(&guess);
        if o.app == app || !is_stranger(&o.app) && !guessed {
            return;
        }
        self.seen.retain(|s| *s != guess);
        let known = self.seen.iter().map(|(a, _)| a).chain(&self.named);
        let first = match name.as_str() {
            "" => !self.open.iter().any(|o| o.app == app),
            _ => !known.into_iter().any(|a| a == app),
        };
        if first && !asks && !name.is_empty() {
            self.seen.push((app.into(), name.clone()));
        }
        let open = self.open.iter_mut().chain(&mut self.front);
        for o in open.filter(|o| o.window.id == id) {
            o.app = match first || asks {
                true => app.into(),
                false => stranger(&o.window),
            };
            o.from = Some(app.to_string()).filter(|a| *a != o.app);
            o.first &= o.from.is_none();
        }
    }

    /// … and this one has got it.
    fn is_now(&mut self, id: u64, fit: Fit) {
        if let Some(o) = self.open.iter_mut().find(|o| o.window.id == id) {
            o.window.maximized = fit == Fit::Fill;
            o.window.fullscreen = false;
            if let (Fit::Own(Some(at)), Some(x)) = (fit, &mut o.x11) {
                x.at = at;
            }
        }
    }

    /// What has to be behind this window: the large one of its app that was
    /// used last, or of the app it was opened from. `None`: it fills the TV
    /// itself.
    pub fn under(&self, id: u64) -> Option<Under> {
        let small = self.get(id).filter(|o| !fills(&o.window))?;
        let picture = |o: &Open| o.picture(self.chosen(o)).is_some();
        if picture(small) {
            return Some(Under::Plain);
        }
        let its = |o: &&Open| {
            let of = [Some(&small.app), small.from.as_ref()];
            let large = fills(&o.window) || picture(o);
            large && !o.window.minimized && of.contains(&Some(&o.app))
        };
        let large = self.ranked().find(its);
        Some(large.map_or(Under::Plain, |o| Under::Window(o.window.id)))
    }

    /// Of several windows that were opened together only the last one is gone
    /// to, and to none that nobody has to look at. (The X server may have said
    /// something about them meanwhile.)
    pub fn sift(&self, mut news: Vec<Event>) -> Vec<Event> {
        for e in &mut news {
            if let Event::Front(o) = e
                && let Some(now) = self.get(o.window.id)
            {
                **o = now.clone();
            }
        }
        let mut done = false;
        news.retain(|e| match e {
            Event::Opened(id) => {
                let goes = !done && !self.get(*id).is_some_and(|o| o.aside);
                done |= goes;
                goes
            }
            _ => true,
        });
        news
    }

    /// Look at the windows there are (`all`: the one used last first).
    pub fn look(&mut self, all: &[Window], now: &Now) -> Vec<Event> {
        let mut events = Vec::new();
        let mut before = std::mem::take(&mut self.open);
        self.go_by_their_names(all, now, &mut before);
        let nameless = |w: &Window| w.app_id.is_empty() && w.title.is_empty();
        let mut new = Vec::new();
        for w in all {
            if w.app_id == SHELL || is_android(w) || nameless(w) {
                continue;
            }
            let old = before.iter().find(|o| o.window.id == w.id);
            if old.is_none() && self.looked {
                new.push(w.id);
            }
            let renamed = old.is_some_and(|o| o.window.app_id != w.app_id);
            let owned = self.owner(w, all, now).is_some();
            if let Some(o) = old.filter(|o| renamed && !owned && !is_stranger(&o.app)) {
                let other = (o.app.clone(), o.window.app_id.clone());
                self.seen.retain(|s| *s != other);
                if !w.app_id.is_empty() && !self.named.contains(&o.app) {
                    self.seen.push((other.0, w.app_id.clone()));
                }
            }
            if old.is_none() && !owned {
                let app = self.must_be_of(w, &before, all, now);
                self.seen.extend(app.map(|app| (app, w.app_id.clone())));
            }
            let mut from = match old {
                Some(o) => o.from.clone(),
                // Those that were there already: who knows.
                None => now.front.filter(|_| self.looked).map(str::to_string),
            };
            // An app may have been installed meanwhile.
            let app = self.owner(w, all, now);
            let app = app
                .or_else(|| match old {
                    Some(o) if renamed && is_stranger(&o.app) => Some(stranger(w)),
                    old => old.map(|o| o.app.clone()),
                })
                .unwrap_or_else(|| match (&from, now.starting) {
                    (Some(from), _) if asks(w) => from.clone(),
                    // Steam's first window does not even say that it is Steam.
                    (_, Some(app)) if w.app_id.is_empty() && !has_one(app, &before, all) => {
                        app.to_string()
                    }
                    _ => stranger(w),
                });
            // Where its first window was opened from counts for the next one
            // (a game goes full screen with another window, say).
            if old.is_none() && is_stranger(&app) {
                let mut known = before.iter().chain(&self.front);
                if let Some(first) = known.find(|o| o.app == app) {
                    from = first.from.clone();
                }
                // Its launcher may have closed its window for it.
                from = from.or_else(|| now.starting.map(str::to_string));
            }
            self.open.push(Open {
                window: w.clone(),
                from: from.filter(|f| *f != app),
                first: old.map_or_else(
                    || now.starting == Some(&app) && !has_one(&app, &before, all),
                    |o| o.first,
                ),
                app,
                x11: old.and_then(|o| o.x11.clone()),
                before: old.and_then(|o| o.before),
                heard: old.and_then(|o| o.heard),
                pid: old.and_then(|o| o.pid),
                game: old.is_some_and(|o| o.game),
                patience: old.map_or(PATIENCE, |o| o.patience),
                aside: old.is_some_and(|o| o.aside),
                asked: old
                    .filter(|o| !renamed || o.x11.is_some())
                    .map_or(0, |o| o.asked),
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
            if !now.leaving {
                self.away = !there;
            }
            events.extend(new.into_iter().map(Event::Opened));
            return events;
        }
        let active = self.open.iter().find(|o| o.window.activated).cloned();
        if let Some(was) = &was
            && !there
            && !self.away
            && new.is_empty()
        {
            // What the compositor shows instead may be anything that was
            // behind it. And anything may be behind that, if it is small.
            let next = self.next(was);
            let shown = active.as_ref().map(|o| o.window.id);
            let small = next.is_some_and(|id| self.under(id).is_some());
            if next.is_none() || next != shown || small {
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
                events.push(Event::Front(Box::new(o)));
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

    /// Nobody knows what this window is called: then it is that of an app that
    /// was just started and has no other one.
    fn must_be_of(&self, w: &Window, before: &[Open], all: &[Window], now: &Now) -> Option<String> {
        if asks(w) || w.parent.is_some() || w.app_id.is_empty() {
            return None;
        }
        let waits = |app: &&str| {
            let named = self.named.iter().any(|a| a == app);
            !named && !has_one(app, before, all)
        };
        let started = [now.overtaken, now.starting].into_iter().flatten();
        started.map(str::to_string).find(|a| waits(&a.as_str()))
    }

    /// An app that calls a window what it should. If it was just started, what
    /// was taken for its window was something else: a game that came first.
    fn go_by_their_names(&mut self, all: &[Window], now: &Now, before: &mut [Open]) {
        for app in now.apps {
            if self.named.contains(&app.id) || !all.iter().any(|w| app.owns(w)) {
                continue;
            }
            self.named.push(app.id.clone());
            if now.starting != Some(&app.id) {
                continue;
            }
            let all = std::mem::take(&mut self.seen).into_iter();
            let (wrong, right): (Vec<_>, _) = all.partition(|(a, _)| *a == app.id);
            self.seen = right;
            for o in before.iter_mut().chain(&mut self.front) {
                if wrong.contains(&(o.app.clone(), o.window.app_id.clone())) {
                    (o.app, o.from) = (stranger(&o.window), None);
                }
            }
        }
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
            .filter(|o| !o.window.minimized && !o.aside && o.window.id != gone.window.id)
            .find(related)
            .map(|o| o.window.id)
    }
}

/// This app had a window already, and has it still.
fn has_one(app: &str, before: &[Open], all: &[Window]) -> bool {
    let there = |o: &Open| all.iter().any(|w| w.id == o.window.id);
    before.iter().any(|o| o.app == app && there(o))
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
    /// The plain window went wrong: small ones do without it.
    no_plain: bool,
    /// The window put in front last, if it seemed to fill the TV.
    alone: Option<u64>,
    pub desk: Desk,
    pub zoom: Zoom,
}

impl Screen {
    /// Every window there is now. `None`: the compositor says nothing.
    pub fn windows(&mut self) -> Option<Vec<Window>> {
        if self.windows.is_none() {
            // They all have new numbers then.
            self.desk = Desk {
                seen: std::mem::take(&mut self.desk.seen),
                named: std::mem::take(&mut self.desk.named),
                larger: std::mem::take(&mut self.desk.larger),
                steady: std::mem::take(&mut self.desk.steady),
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

    /// Put a window in front, and behind a small one what belongs there.
    /// `false`: it is gone.
    pub fn show(&mut self, id: u64) -> bool {
        self.desk.goes_to(id);
        // (Before anybody sees it.)
        self.zooms(Some(id));
        self.settle(id);
        self.raise(id)
    }

    fn raise(&mut self, id: u64) -> bool {
        let under = self.desk.under(id);
        self.alone = under.is_none().then_some(id);
        match under {
            // (Behind a game's picture there is nothing.)
            Some(Under::Window(large)) if self.desk.under(large).is_some() => {
                self.raise(large);
            }
            Some(Under::Window(large)) => {
                self.act(large, Act::Show);
            }
            Some(Under::Plain) if !self.no_plain => {
                if let Some(Err(e)) = self.windows.as_mut().map(Windows::cover) {
                    eprintln!("catostv: no plain window behind a small one: {e}");
                    self.no_plain = true;
                    self.lost();
                }
            }
            _ => {}
        }
        self.act(id, Act::Show)
    }

    /// Put this window in front, or what was behind it if it has gone since
    /// it was chosen. `false`: there is neither.
    pub fn bring(&mut self, id: u64) -> bool {
        // (It may have gone before anybody has looked.)
        let front = self.desk.front.as_ref().filter(|o| o.window.id == id);
        let it = self.desk.get(id).or(front).cloned();
        let next = it.and_then(|o| self.desk.next(&o));
        self.show(id) || next.is_some_and(|id| self.show(id))
    }

    /// This window is in front, or nothing of the apps' (`None`): the display
    /// is drawn as large as its picture needs it, or as usual. `false`: it is.
    pub fn zooms(&mut self, front: Option<u64>) -> bool {
        let picture = front.and_then(|id| self.desk.picture(id));
        if self.zoom.is_for(picture) {
            return false;
        }
        let prefs = display::load_prefs();
        if let Err(e) = self.zoom.to(&prefs, picture) {
            eprintln!("catostv: can't draw the display as large as a game: {e}");
        }
        true
    }

    /// What the X server says about the window in front now ([`Desk::sees`]).
    pub fn sees(&mut self, id: u64, x: x11::Window) -> Option<String> {
        self.zoom.sees(x.screen);
        self.desk.sees(id, x, self.is_fresh())
    }

    /// The display was set to another size a moment ago. Windows may change
    /// with it.
    pub fn is_fresh(&self) -> bool {
        self.zoom.changed_within(CHANGES)
    }

    /// Give an X11 window the size and the place it needs. `false`: it has
    /// them.
    pub fn settle(&mut self, id: u64) -> bool {
        // (One that is moved while it changes takes the wrong size for its own.)
        if self.zoom.changed_within(ANSWERS) && self.desk.may_change(id) {
            return false;
        }
        let its = self.zoom.is_for(self.desk.picture(id));
        let tv = self.zoom.screen().filter(|_| its);
        let Some(fit) = self.desk.needs(id, tv) else {
            return false;
        };
        let was = self.desk.get(id).and_then(|o| o.x11.as_ref());
        let was = was.map(|x| (x.id, (x.at.w, x.at.h)));
        self.resize(id, fit);
        // The compositor moves no window that fills the TV.
        if let (Fit::Own(Some(at)), Some((window, size))) = (fit, was)
            && let Err(e) = x11::put(window, at, size != (at.w, at.h))
        {
            eprintln!("catostv: can't move a window: {e}");
        }
        true
    }

    fn resize(&mut self, id: u64, fit: Fit) {
        let fill = fit == Fit::Fill;
        let full = self.desk.get(id).is_some_and(|o| o.window.fullscreen);
        self.desk.is_now(id, fit);
        if full {
            self.act(id, Act::Fullscreen(false));
        }
        self.act(id, Act::Maximize(fill));
        // The X server may say so when the window is in front already.
        let front = self.desk.get(id).is_some_and(|o| o.window.activated);
        if !fill && front && self.alone == Some(id) {
            self.raise(id);
        }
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
    let seen = |o: &&Open| {
        let secret = hidden(&o.app) || hidden(&home_app(open, &o.app));
        !dialog(o) && !o.aside && !secret
    };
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
    use crate::toplevel::MANAGER_INTERFACE;
    use crate::wayland::fake::pair;
    use crate::wayland::{Arg, DISPLAY, REGISTRY, rd_u32};
    use crate::x11::{Area, Kind};
    use std::thread;

    /// It fills the TV, as a program's own window does.
    fn window(id: u64, app_id: &str) -> Window {
        Window {
            maximized: true,
            ..small(id, app_id)
        }
    }

    fn small(id: u64, app_id: &str) -> Window {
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
        leaving: bool,
        front: Option<String>,
        starting: Option<String>,
        overtaken: Option<String>,
    }

    impl Tv {
        fn new(all: &[Window], front: &str) -> Self {
            let mut tv = Self {
                desk: Desk::default(),
                apps: apps(),
                behind: true,
                leaving: false,
                front: Some(front.into()),
                starting: None,
                overtaken: None,
            };
            tv.look(all);
            tv
        }

        /// A look, after which CatosTV knows what counts as in front.
        fn look(&mut self, all: &[Window]) -> Vec<Event> {
            let now = Now {
                behind: self.behind,
                leaving: self.leaving,
                apps: &self.apps,
                front: self.front.as_deref(),
                starting: self.starting.as_deref(),
                overtaken: self.overtaken.as_deref(),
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
    fn a_window_that_goes_while_it_is_coming_leaves_no_empty_screen() {
        let mut tv = Tv::new(&[], "steam");
        (tv.behind, tv.starting) = (false, Some("steam".into()));
        assert_eq!(tv.look(&[window(1, "steam")]), [Event::Opened(1)]);
        tv.desk.goes_to(1);
        // The compositor has put it in front; CatosTV's last frame is not old
        // enough yet to say that it is hidden. And the window is gone again.
        tv.leaving = true;
        assert_eq!(tv.look(&[]), []);
        (tv.behind, tv.leaving) = (true, false);
        let app = "steam".to_string();
        let nothing = Event::Nothing {
            app,
            minimized: false,
        };
        assert_eq!(tv.look(&[]), [nothing]);
    }

    #[test]
    fn a_window_that_was_gone_before_it_came_is_settled() {
        let mut tv = Tv::new(&[], "steam");
        (tv.behind, tv.starting) = (false, Some("steam".into()));
        assert_eq!(tv.look(&[window(1, "steam")]), [Event::Opened(1)]);
        tv.desk.goes_to(1);
        // CatosTV still has the keys: nothing has happened.
        assert_eq!(tv.look(&[]), []);
        tv.behind = true;
        assert_eq!(tv.look(&[]), []);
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

    /// What this window counts as, and where it was opened from.
    fn whose(tv: &Tv, id: u64) -> (&str, Option<&str>) {
        let o = tv.desk.get(id).unwrap();
        (o.app.as_str(), o.from.as_deref())
    }

    const HALF_LIFE: &str = "window:hl2_linux";

    /// A game was started in Steam. Home, Firefox, and now the game's window
    /// comes, before that of Firefox.
    fn overtaken_by_a_game() -> Tv {
        let mut tv = Tv::new(&[in_front(window(1, "steam"))], "steam");
        (tv.behind, tv.front) = (false, Some("firefox".into()));
        tv.starting = tv.front.clone();
        let all = [window(2, "hl2_linux"), window(1, "steam")];
        assert_eq!(tv.look(&all), [Event::Opened(2)]);
        tv
    }

    #[test]
    fn a_game_that_overtakes_an_app_is_not_taken_for_it_for_good() {
        let mut tv = overtaken_by_a_game();
        assert_eq!(whose(&tv, 2), ("firefox", None));
        tv.desk.goes_to(2);
        tv.behind = true;
        let fox = window(3, "org.mozilla.firefox");
        let (game, steam) = (window(2, "hl2_linux"), window(1, "steam"));
        tv.look(&[in_front(fox), game.clone(), steam.clone()]);
        assert_eq!(whose(&tv, 3), ("firefox", None));
        assert_eq!(whose(&tv, 2), (HALF_LIFE, None));
        // The next time it is what it is at once.
        (tv.starting, tv.front) = (None, Some("steam".into()));
        tv.look(&[in_front(steam.clone())]);
        tv.look(&[in_front(window(4, "hl2_linux")), steam]);
        assert_eq!(whose(&tv, 4), (HALF_LIFE, Some("steam")));
    }

    #[test]
    fn a_launcher_that_closes_its_window_is_not_its_game() {
        let mut tv = Tv::new(&[], "modrinth");
        tv.starting = tv.front.clone();
        tv.look(&[in_front(launcher())]);
        tv.look(&[]);
        // (CatosTV has shown Home meanwhile.)
        tv.front = None;
        tv.look(&[in_front(game())]);
        assert_eq!(whose(&tv, 2), ("window:minecraft", Some("modrinth")));
    }

    /// An X11 window whose process was started by this app.
    fn by(w: &Window, app: &str) -> x11::Window {
        x11::Window {
            id: w.id as u32,
            app: Some(app.into()),
            ..x11(w, Some(Kind::Normal), [0, 0, 1920, 1080])
        }
    }

    #[test]
    fn the_process_says_what_a_window_belongs_to() {
        let mut tv = overtaken_by_a_game();
        let news = vec![Event::Opened(2)];
        tv.desk.hears(&[by(&window(2, "hl2_linux"), "steam")]);
        assert_eq!(tv.desk.sift(news.clone()), news);
        assert_eq!(whose(&tv, 2), (HALF_LIFE, Some("steam")));
        // Firefox has still to come, with a window of any name.
        let (game, steam) = (window(2, "hl2_linux"), window(1, "steam"));
        tv.look(&[window(3, "Navigator"), game, steam]);
        assert_eq!(whose(&tv, 3), ("firefox", None));
        tv.desk.hears(&[by(&window(3, "Navigator"), "firefox")]);
        assert_eq!(whose(&tv, 3), ("firefox", None));
        // An app that is known by its name stays that: a link opened it.
        let fox = in_front(window(4, "org.mozilla.firefox"));
        tv.behind = true;
        let news = tv.look(std::slice::from_ref(&fox));
        tv.desk.hears(&[by(&fox, "steam")]);
        assert_eq!(whose(&tv, 4).0, "firefox");
        assert_eq!(front_app(&tv.desk.sift(news)), Some("firefox"));
    }

    #[test]
    fn a_window_that_comes_late_is_its_apps_if_the_process_says_so() {
        // It took its time, or stood in the tray. Nobody knows its name.
        let mut tv = Tv::new(&[in_front(window(1, "steam"))], "steam");
        let kodi = in_front(window(2, "KodiX"));
        let news = tv.look(&[kodi.clone(), window(1, "steam")]);
        tv.desk.hears(&[by(&kodi, "kodi")]);
        assert_eq!(whose(&tv, 2), ("kodi", None));
        assert_eq!(front_app(&tv.desk.sift(news)), Some("kodi"));
        // What asks something asks it for the app that has started it.
        let asks = in_front(small(3, "zenity"));
        tv.look(&[asks.clone(), kodi, window(1, "steam")]);
        tv.desk.hears(&[by(&asks, "steam")]);
        assert_eq!(whose(&tv, 3), ("steam", None));
    }

    #[test]
    fn a_window_without_a_name_is_that_of_its_process() {
        // Steam's updater says nothing but "Steam", in its title.
        let updater = Window {
            title: "Steam".into(),
            ..in_front(small(2, ""))
        };
        let mut tv = Tv::new(&[], "steam");
        tv.look(std::slice::from_ref(&updater));
        tv.desk.hears(&[by(&updater, "steam")]);
        assert_eq!(whose(&tv, 2), ("steam", None));
        // Next to a window that is Steam's it is another program's.
        let mut tv = Tv::new(&[in_front(window(1, "steam"))], "steam");
        tv.look(&[updater.clone(), window(1, "steam")]);
        tv.desk.hears(&[by(&updater, "steam")]);
        assert_eq!(whose(&tv, 2), ("window:steam", Some("steam")));
    }

    #[test]
    fn a_hidden_apps_game_stays_hidden_over_another_app() {
        let mut tv = Tv::new(&[window(1, "org.gnome.Diary")], "diary");
        let fox = window(2, "org.mozilla.firefox");
        tv.front = Some("firefox".into());
        tv.look(&[in_front(fox.clone()), window(1, "org.gnome.Diary")]);
        let game = in_front(window(3, "secret-game"));
        tv.look(&[game.clone(), fox, window(1, "org.gnome.Diary")]);
        tv.desk.hears(&[by(&game, "diary")]);
        assert_eq!(whose(&tv, 3).1, Some("diary"));
        assert_eq!(tv.desk.front_card(&tv.apps), None);
        let names: Vec<_> = all_cards(&tv.desk).into_iter().map(|c| c.app).collect();
        assert!(
            !names.contains(&"window:secret-game".to_string()),
            "{names:?}"
        );
    }

    #[test]
    fn a_hidden_app_that_is_overtaken_stays_hidden() {
        let mut tv = Tv::new(&[], "firefox");
        (tv.starting, tv.overtaken) = (tv.front.clone(), Some("diary".into()));
        tv.look(&[in_front(window(1, "secret-viewer"))]);
        assert_eq!(whose(&tv, 1).0, "diary");
        // Now it has one. The next one is Firefox's.
        tv.look(&[in_front(window(2, "Navigator")), window(1, "secret-viewer")]);
        assert_eq!(whose(&tv, 2).0, "firefox");
    }

    #[test]
    fn an_app_is_found_by_what_it_has_opened_if_its_own_name_is_not_known() {
        // A picture first, and its large window while that is still there.
        let mut tv = Tv::new(&[], "kodi");
        tv.starting = tv.front.clone();
        tv.look(&[in_front(window(1, "KodiSplash"))]);
        tv.look(&[in_front(window(2, "KodiX")), window(1, "KodiSplash")]);
        assert_eq!(whose(&tv, 2), ("window:kodix", Some("kodi")));
        tv.look(&[in_front(window(2, "KodiX"))]);
        assert_eq!(tv.window_of("kodi"), Some(2));
        // A launcher that stands in the tray while its game runs is not that.
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        tv.look(&[in_front(game()), launcher()]);
        tv.look(&[in_front(game())]);
        assert_eq!(whose(&tv, 2), ("window:minecraft", Some("modrinth")));
        assert_eq!(tv.window_of("modrinth"), None);
    }

    #[test]
    fn a_window_that_says_its_name_late_stays_what_it_was() {
        let mut tv = Tv::new(&[], "kodi");
        tv.starting = tv.front.clone();
        for name in ["", "electron", "KodiX"] {
            let w = Window {
                title: "Kodi".into(),
                ..in_front(window(1, name))
            };
            tv.look(&[w]);
            assert_eq!(whose(&tv, 1), ("kodi", None), "{name}");
        }
        // The next one has that name at once.
        tv.starting = None;
        tv.look(&[in_front(window(2, "KodiX")), window(1, "KodiX")]);
        assert_eq!(whose(&tv, 2).0, "kodi");
        // And a game stays one.
        let mut tv = Tv::new(&[in_front(launcher())], "modrinth");
        for name in ["java", "Minecraft"] {
            tv.look(&[in_front(window(2, name)), launcher()]);
            assert_eq!(whose(&tv, 2).1, Some("modrinth"), "{name}");
        }
        assert_eq!(whose(&tv, 2).0, "window:minecraft");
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
        // A Flatpak that was entered by hand.
        let steam = ["com.valvesoftware.Steam", "Steam"];
        assert_eq!(own("flatpak run com.valvesoftware.Steam"), steam);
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
        let pid = |tv: &Tv| {
            let all = all_cards(&tv.desk);
            all.iter()
                .find(|c| c.name.starts_with("Minecraft"))
                .and_then(|c| c.pid)
        };
        // The game comes, and gets its title a moment later.
        let mut early = in_front(game());
        early.title.clear();
        tv.look(&[early, launcher()]);
        let says = [x("Minecraft* 1.21.4", "Minecraft* 1.21.4 2", 4711)];
        tv.desk.hears(&says);
        assert_eq!(pid(&tv), None);
        tv.look(&[in_front(game()), launcher()]);
        tv.desk.hears(&says);
        assert_eq!(pid(&tv), Some(4711));
        // It says it once. The title may change after that.
        let mut playing = in_front(game());
        playing.title = "Minecraft* 1.21.4 - Singleplayer".into();
        tv.look(&[playing, launcher()]);
        assert!(tv.desk.hears(&says).is_empty());
        assert_eq!(pid(&tv), Some(4711));
        // The launcher is no X11 program. Nobody asks for ever.
        for _ in 0..ASKS {
            tv.desk.hears(&says);
        }
        assert!(!tv.desk.asks());
        assert_eq!(named(&all_cards(&tv.desk), "Modrinth").pid, None);
    }

    /// An X11 window of this size on a Full HD TV.
    fn x11(w: &Window, kind: Option<Kind>, at: [i32; 4]) -> x11::Window {
        let area = |[x, y, w, h]: [i32; 4]| Area { x, y, w, h };
        x11::Window {
            class: w.app_id.clone(),
            title: w.title.clone(),
            kind,
            titled: true,
            at: area(at),
            screen: area(TV),
            ..x11::Window::default()
        }
    }

    const TV: [i32; 4] = [1366, 0, 1920, 1080];

    fn own(x: i32, y: i32, w: i32, h: i32) -> Option<Fit> {
        Some(Fit::Own(Some(Area { x, y, w, h })))
    }

    #[test]
    fn x11_windows_get_the_size_they_are_made_for() {
        let normal = Some(Kind::Normal);
        let steam = window(1, "steam");
        // Steam's sign-in window, stretched by the compositor's rule.
        let mut sign_in = x11(&steam, normal, TV);
        sign_in.fixed = Some((700, 440));
        let middle = 1366 + (1920 - 700) / 2;
        let top = (1080 - 440 + TITLE) / 2;
        assert_eq!(fit(&steam, &sign_in), own(middle, top, 700, 440));
        // It draws its title itself, so nothing is above it.
        sign_in.titled = false;
        assert_eq!(fit(&steam, &sign_in), own(middle, 320, 700, 440));
        // At its own size it is right, if it is in the middle.
        let small = small(1, "steam");
        sign_in.at = Area {
            x: middle,
            y: 321,
            w: 700,
            h: 440,
        };
        assert_eq!(fit(&small, &sign_in), None);
        sign_in.at.x = 1366;
        assert_eq!(fit(&small, &sign_in), own(middle, 320, 700, 440));
        // No room for a title: the picture comes first.
        let mut old = x11(&steam, None, TV);
        old.fixed = Some((1440, 1080));
        assert_eq!(fit(&steam, &old), own(1606, 0, 1440, 1080));
        // As large as the TV: that one fills it. Larger: nobody can help it.
        old.fixed = Some((1920, 1080));
        assert_eq!(fit(&steam, &old), None);
        assert_eq!(fit(&small, &old), Some(Fit::Fill));
        for size in [(1280, 1100), (2560, 720)] {
            old.fixed = Some(size);
            assert_eq!(fit(&steam, &old), None, "{size:?}");
            assert_eq!(fit(&small, &old), None, "{size:?}");
        }
        // Full screen is full screen.
        let mut film = steam.clone();
        film.fullscreen = true;
        sign_in.belongs = true;
        assert_eq!(fit(&film, &sign_in), None);
    }

    #[test]
    fn x11_programs_fill_the_tv_and_their_dialogs_do_not() {
        let (small, large) = (small(1, "xterm"), window(1, "xterm"));
        let at = [1400, 50, 484, 316];
        // An old program does not say what its window is.
        assert_eq!(fit(&small, &x11(&small, None, at)), Some(Fit::Fill));
        assert_eq!(fit(&large, &x11(&large, None, TV)), None);
        assert_eq!(fit(&large, &x11(&large, Some(Kind::Normal), TV)), None);
        // A question, by what it says or by whose it is.
        let middle = own(1366 + 718, (1080 - 316 + TITLE) / 2, 484, 316);
        let asks = x11(&small, Some(Kind::Dialog), at);
        assert_eq!(fit(&small, &asks), middle);
        // A picture while it starts has no title.
        let splash = x11(&small, Some(Kind::Splash), at);
        let higher = own(1366 + 718, (1080 - 316) / 2, 484, 316);
        assert_eq!(fit(&small, &splash), higher);
        let mut its = x11(&small, None, at);
        its.belongs = true;
        assert_eq!(fit(&small, &its), middle);
        // How large it was before the rule stretched it, nobody knows.
        its.kind = Some(Kind::Normal);
        its.at = Area {
            x: 1366,
            y: 0,
            w: 1920,
            h: 1080,
        };
        assert_eq!(fit(&large, &its), Some(Fit::Own(None)));
        // What has a place of its own stays there.
        let toast = x11(&small, Some(Kind::Aside), at);
        assert_eq!(fit(&small, &toast), None);
        assert_eq!(fit(&large, &toast), Some(Fit::Own(None)));
    }

    /// Steam, and a game from it that has just come. The X server says this
    /// about the game.
    fn playing(game: &Window, says: &x11::Window) -> Tv {
        let steam = window(1, "steam");
        let mut tv = Tv::new(&[in_front(steam.clone())], "steam");
        tv.look(&[in_front(game.clone()), steam.clone()]);
        assert_eq!(
            tv.desk.hears(&[x11(&steam, None, TV), says.clone()]),
            [2, 1]
        );
        assert_eq!(tv.desk.picture(2).is_some(), says.switched.is_some());
        // It has been there for a while.
        for o in &mut tv.desk.open {
            o.heard = None;
        }
        tv
    }

    /// An old game's window.
    fn old_game(w: i32, h: i32) -> (Window, x11::Window) {
        let window = small(2, "ja2");
        let says = x11::Window {
            id: 7,
            fixed: Some((w, h)),
            game: true,
            ..x11(&window, Some(Kind::Normal), [1366, 0, w, h])
        };
        (window, says)
    }

    /// The TV as it is while that picture is as large as it can be.
    fn tv_for(w: i32, h: i32) -> Option<Area> {
        let (x, y) = (1366, 0);
        Some(Area { x, y, w, h })
    }

    #[test]
    fn an_old_games_picture_is_to_be_as_large_as_the_tv() {
        let (window, says) = old_game(1024, 768);
        let mut tv = playing(&window, &says);
        let picture = Picture {
            w: 1024,
            h: 768,
            display: (1366, 0),
        };
        assert_eq!(tv.desk.picture(2), Some(picture));
        assert_eq!(tv.desk.picture(1), None, "Steam fills the TV by itself");
        // In the middle of the TV as it is then. There is no room for a title.
        let now = tv_for(1365, 768);
        assert_eq!(tv.desk.needs(2, now), own(1366 + 170, 0, 1024, 768));
        // There is nothing behind it, least of all Steam.
        assert_eq!(tv.desk.under(2), Some(Under::Plain));
        // It has its place now.
        let mut placed = says.clone();
        placed.at = Area { x: 1536, ..says.at };
        tv.desk.sees(2, placed.clone(), false);
        assert_eq!(tv.desk.needs(2, now), None);
        assert_eq!(tv.desk.watched(), Some((2, 7)), "the next level may differ");
        // As wide as the TV: it is exactly that, and no window that fills it.
        placed.fixed = Some((1280, 720));
        placed.at.w = 1280;
        tv.desk.sees(2, placed, false);
        let wide = tv.desk.needs(2, tv_for(1280, 720));
        assert_eq!(wide, own(1366, 0, 1280, 720));
        // What it asks is as large as the rest of it, and the game stays there.
        let asks = Window {
            parent: Some(2),
            ..small(3, "ja2")
        };
        tv.look(&[
            in_front(asks.clone()),
            window,
            super::tests::window(1, "steam"),
        ]);
        let question = x11::Window {
            id: 8,
            belongs: true,
            game: true,
            ..x11(&asks, Some(Kind::Dialog), [1400, 50, 400, 200])
        };
        tv.desk.hears(&[question]);
        assert_eq!(tv.desk.picture(3).map(|p| (p.w, p.h)), Some((1280, 720)));
        assert_eq!(tv.desk.under(3), Some(Under::Window(2)));
    }

    #[test]
    fn only_games_and_only_their_pictures_are_drawn_larger() {
        let picture = |w, h, change: fn(&mut x11::Window)| {
            let (window, mut says) = old_game(w, h);
            change(&mut says);
            let tv = playing(&window, &says);
            tv.desk.picture(2).map(|p| (p.w, p.h))
        };
        let shown = |w, h| picture(w, h, |_| {}) == Some((w, h));
        let sizes = [
            (640, 480),
            (800, 600),
            (1280, 1024),
            (1366, 768),
            (816, 624),
        ];
        for (w, h) in sizes {
            assert!(shown(w, h), "{w}×{h}");
        }
        // Questions, and programs that come before the game.
        for (w, h) in [(400, 300), (600, 400), (900, 600), (500, 700)] {
            assert!(!shown(w, h), "{w}×{h}");
        }
        assert_eq!(picture(1024, 768, |x| x.game = false), None);
        assert_eq!(picture(1024, 768, |x| x.belongs = true), None);
        assert_eq!(picture(1024, 768, |x| x.kind = Some(Kind::Splash)), None);
        // One that can have any size is asked to fill the TV.
        assert_eq!(picture(1024, 768, |x| x.fixed = None), None);
        // The resolution it has asked for is its picture, whatever that is.
        let asked = picture(1024, 768, |x| {
            (x.game, x.fixed, x.switched) = (false, None, Some((720, 480)));
        });
        assert_eq!(asked, Some((720, 480)));
    }

    #[test]
    fn a_game_that_only_believes_it_has_the_whole_tv_is_put_in_its_middle() {
        // (SDL. It draws in the corner.)
        let (mut window, mut says) = old_game(1024, 768);
        window.fullscreen = true;
        (says.fixed, says.game) = (None, false);
        (says.at.w, says.at.h) = (1920, 1080);
        // One with the TV's own resolution is right as it is.
        let mut tv = playing(&window, &says);
        assert_eq!((tv.desk.picture(2), tv.desk.needs(2, None)), (None, None));
        assert_eq!(tv.desk.watched(), Some((2, 7)), "it may ask for one later");
        says.switched = Some((1024, 768));
        let mut tv = playing(&window, &says);
        // Taken out of full screen it is a window of that size. It has made up
        // its mind by then: there is nothing to wait for.
        let mut tv_now = Tv::new(&[], "steam");
        tv_now.look(&[in_front(window.clone())]);
        tv_now.desk.hears(&[says.clone()]);
        let mut out = says.clone();
        (out.switched, out.fixed) = (None, Some((1024, 768)));
        tv_now.desk.is_now(2, Fit::Own(None));
        tv_now.desk.sees(2, out, true);
        assert!(tv_now.desk.picture(2).is_some());
        assert_eq!(tv.desk.needs(2, None), Some(Fit::Own(None)));
        tv.desk.is_now(2, Fit::Own(None));
        // Whatever size it has got by that: it draws that much.
        says.at = Area {
            x: 1366,
            y: 0,
            w: 800,
            h: 600,
        };
        tv.desk.sees(2, says.clone(), false);
        let now = tv_for(1365, 768);
        assert_eq!(tv.desk.needs(2, now), own(1536, 0, 1024, 768));
        // It insists. So be it: the picture is in the corner, but large.
        let asked = (0..200).filter(|_| {
            for w in tv.desk.open.iter_mut().filter(|o| o.window.id == 2) {
                w.window.fullscreen = true;
            }
            tv.desk.needs(2, now).is_some()
        });
        assert!((1..5).contains(&asked.count()));
        assert!(tv.desk.picture(2).is_some());
    }

    /// The same as Proton makes it, and somebody wants it larger.
    fn windows_game(w: i32, h: i32) -> (Tv, x11::Window) {
        let window = small(2, "steam_app_2229830");
        let says = x11::Window {
            class: window.app_id.clone(),
            title: window.title.clone(),
            ..old_game(w, h).1
        };
        let mut tv = playing(&window, &says);
        assert_eq!(tv.desk.picture(2), None, "not by itself");
        assert_eq!(tv.desk.is_larger(2), Some(false));
        tv.desk
            .choose(&[("window:steam_app_2229830".to_string(), true)]);
        assert!(tv.desk.picture(2).is_some());
        (tv, says)
    }

    /// What the X server says: the window has this size now, and the TV that.
    fn sized(says: &x11::Window, own: (i32, i32), tv: (i32, i32)) -> x11::Window {
        let mut x = says.clone();
        (x.fixed, x.at.w, x.at.h) = (Some(own), own.0, own.1);
        (x.screen.w, x.screen.h) = tv;
        x
    }

    #[test]
    fn a_windows_game_that_keeps_its_share_of_the_tv_gets_its_size_back() {
        const LARGER: (i32, i32) = (1365, 768);
        const USUAL: (i32, i32) = (1920, 1080);
        // Proton 11 makes its windows smaller by as much as the display is
        // drawn larger. Or the compositor insists on the old size, and then the
        // game believes that it is larger than the TV.
        for (gives_way, after) in [((720, 539), (1024, 768)), ((1024, 754), (1440, 1060))] {
            let (mut tv, says) = windows_game(1024, 768);
            let mut looks = |own, display| {
                let found = tv.desk.sees(2, sized(&says, own, display), true);
                (found.is_some(), tv.desk.picture(2).is_some())
            };
            // It takes a moment.
            assert_eq!(looks((1024, 768), LARGER), (false, true));
            assert_eq!(looks(gives_way, LARGER), (true, false));
            assert_eq!(looks(after, USUAL), (false, false));
            assert_eq!(tv.desk.is_larger(2), None, "there is no choice");
            let middle = own(1366 + 448, (1080 - 768 + TITLE) / 2, 1024, 768);
            assert_eq!(tv.desk.needs(2, None), middle);
            // It may insist.
            let asked = (0..200).filter(|_| {
                tv.desk.sees(2, sized(&says, (1440, 1060), USUAL), true);
                tv.desk.needs(2, None).is_some()
            });
            assert!((1..5).contains(&asked.count()));
            // From now on it has the size that it gives itself.
            tv.desk.sees(2, sized(&says, (800, 600), USUAL), false);
            tv.desk.choose(&[]);
            let middle = own(1366 + 560, (1080 - 600 + TITLE) / 2, 800, 600);
            assert_eq!(tv.desk.needs(2, None), middle);
        }
    }

    #[test]
    fn a_windows_game_that_changes_its_own_window_is_still_drawn_larger() {
        let changes = |to: (i32, i32), fresh: bool| {
            let (mut tv, says) = windows_game(1600, 900);
            let display = (1600, 900);
            tv.desk.sees(2, sized(&says, (1600, 900), display), true);
            tv.desk.sees(2, sized(&says, (1600, 900), display), fresh);
            tv.desk.sees(2, sized(&says, to, display), fresh);
            tv.desk.picture(2).map(|p| (p.w, p.h))
        };
        // Right after the display, but neither its share nor the old size …
        assert_eq!(changes((1024, 768), true), Some((1024, 768)));
        // … or about its share, but much later, in its own settings.
        assert_eq!(changes((1366, 768), false), Some((1366, 768)));
        assert_eq!(changes((1334, 750), true), None);
    }

    #[test]
    fn what_was_chosen_for_a_game_counts() {
        let chosen = |on: bool| [("window:ja2".to_string(), on)];
        let (mut window, mut says) = old_game(1024, 768);
        let mut tv = playing(&window, &says);
        assert_eq!(tv.desk.is_larger(2), Some(true));
        assert_eq!(tv.desk.is_larger(1), None, "not for Steam itself");
        // Not larger: in the middle, with its title.
        tv.desk.choose(&chosen(false));
        assert_eq!(
            (tv.desk.picture(2), tv.desk.is_larger(2)),
            (None, Some(false))
        );
        let middle = own(1366 + 448, (1080 - 768 + TITLE) / 2, 1024, 768);
        assert_eq!(tv.desk.needs(2, None), middle);
        // One that can have any size, but draws in a corner of it all the same.
        window.maximized = true;
        (says.fixed, says.game) = (None, false);
        says.at = tv_for(1920, 1080).unwrap();
        let mut full = window.clone();
        full.fullscreen = true;
        let mut tv = playing(&full, &says);
        tv.desk.choose(&chosen(true));
        assert_eq!(tv.desk.is_larger(2), None, "it is full screen");
        assert_eq!(tv.desk.needs(2, None), None);
        let mut tv = playing(&window, &says);
        assert_eq!(
            (tv.desk.needs(2, None), tv.desk.is_larger(2)),
            (None, Some(false))
        );
        tv.desk.choose(&chosen(true));
        assert_eq!(tv.desk.is_larger(2), Some(true));
        assert_eq!(tv.desk.needs(2, None), Some(Fit::Own(None)));
        tv.desk.is_now(2, Fit::Own(None));
        (says.at.w, says.at.h) = (900, 500);
        tv.desk.sees(2, says, false);
        assert_eq!(tv.desk.picture(2).map(|p| (p.w, p.h)), Some((900, 500)));
        let now = tv_for(900, 506);
        assert_eq!(tv.desk.needs(2, now), own(1366, 3, 900, 500));
    }

    #[test]
    fn windows_of_the_same_name_are_told_apart() {
        // Steam's first window and its large one are both called Steam.
        let steam = |id| Window {
            title: "Steam".into(),
            ..small(id, "steam")
        };
        let mut tv = Tv::new(&[in_front(steam(1))], "steam");
        let said = |kind, pid| x11::Window {
            pid: Some(pid),
            ..x11(&steam(1), kind, [1400, 50, 480, 176])
        };
        let first = said(Some(Kind::Dialog), 1);
        let second = said(None, 2);
        tv.look(&[in_front(steam(2)), steam(1)]);
        assert_eq!(tv.desk.hears(&[first.clone(), second.clone()]), [2, 1]);
        let pid = |id| tv.desk.get(id).unwrap().pid;
        assert_eq!((pid(1), pid(2)), (Some(1), Some(2)));
        assert_eq!(tv.desk.needs(2, None), Some(Fit::Fill));
        let middle = own(1366 + 720, (1080 - 176 + TITLE) / 2, 480, 176);
        assert_eq!(tv.desk.needs(1, None), middle);
    }

    #[test]
    fn a_window_is_only_matched_when_both_lists_agree() {
        let steam = |id| Window {
            title: "Steam".into(),
            ..small(id, "steam")
        };
        let said = |id: u32| x11::Window {
            id,
            pid: Some(id),
            ..x11(&steam(1), None, [0, 0, 480, 176])
        };
        let mut tv = Tv::new(&[in_front(steam(1))], "steam");
        let hears = |tv: &mut Tv, all: &[u32]| {
            let all: Vec<_> = all.iter().map(|id| said(*id)).collect();
            let found = tv.desk.hears(&all).into_iter();
            let its = |id| tv.desk.get(id).unwrap().x11.as_ref().unwrap().id;
            found.map(|id| (id, its(id))).collect::<Vec<_>>()
        };
        // The compositor hasn't told of the second one yet.
        assert_eq!(hears(&mut tv, &[10, 11]), []);
        tv.look(&[in_front(steam(2)), steam(1)]);
        assert_eq!(hears(&mut tv, &[10, 11]), [(2, 11), (1, 10)]);
        // One that belongs to another window is out of the question.
        tv.look(&[in_front(steam(3)), steam(2)]);
        assert_eq!(hears(&mut tv, &[12, 11]), [(3, 12)]);
        // Some are on one list only, for good (a menu, say).
        tv.look(&[in_front(steam(4)), steam(3)]);
        let all: Vec<_> = (0..ASKS).map(|_| hears(&mut tv, &[12, 13, 14])).collect();
        assert_eq!(all.concat(), [(4, 14)]);
    }

    #[test]
    fn behind_a_small_window_is_its_own_app_or_nothing() {
        let fox = window(1, "org.mozilla.firefox");
        let mut tv = Tv::new(&[in_front(fox.clone())], "firefox");
        assert_eq!(tv.desk.under(1), None, "it fills the TV");
        // Steam is opened from Home: nothing but the browser is there.
        (tv.behind, tv.front) = (false, None);
        let sign_in = small(2, "steam");
        assert_eq!(tv.look(&[sign_in.clone(), fox.clone()]), [Event::Opened(2)]);
        assert_eq!(tv.desk.under(2), Some(Under::Plain));
        // Later it has a large one. Its list of friends is small again.
        let (large, friends) = (window(3, "steam"), small(4, "steam"));
        tv.behind = true;
        tv.look(&[in_front(large.clone()), sign_in, fox.clone()]);
        tv.look(&[in_front(friends.clone()), large.clone(), fox.clone()]);
        assert_eq!(tv.desk.under(4), Some(Under::Window(3)));
        let put_away = Window {
            minimized: true,
            ..large.clone()
        };
        tv.look(&[in_front(friends.clone()), put_away, fox.clone()]);
        assert_eq!(tv.desk.under(4), Some(Under::Plain));
        // A game's own small window comes over Steam, where it was started.
        tv.look(&[in_front(large.clone()), friends.clone(), fox.clone()]);
        let asks = small(5, "launcher.exe");
        tv.look(&[in_front(asks), large, friends, fox]);
        assert_eq!(tv.desk.under(5), Some(Under::Window(3)));
        assert_eq!(tv.desk.under(99), None);
    }

    #[test]
    fn a_window_without_a_name_is_that_of_the_new_app() {
        let mut tv = Tv::new(&[], "");
        (tv.behind, tv.front) = (false, None);
        tv.starting = Some("steam".into());
        let updater = Window {
            title: "Steam".into(),
            ..window(1, "")
        };
        tv.look(std::slice::from_ref(&updater));
        assert_eq!(tv.desk.open()[0].app, "steam");
        // It stays that, and somebody else's is not.
        tv.starting = None;
        let other = Window {
            title: "Setup".into(),
            ..window(2, "")
        };
        tv.look(&[other.clone(), updater.clone()]);
        let apps: Vec<_> = tv.desk.open().iter().map(|o| o.app.as_str()).collect();
        assert_eq!(apps, ["window:setup", "steam"]);
        // Once it has a window of its own, the next one is not its first.
        tv.starting = Some("steam".into());
        let third = Window {
            id: 3,
            title: "Notes".into(),
            ..other
        };
        tv.look(&[third, updater]);
        assert_eq!(tv.desk.open()[0].app, "window:notes");
    }

    /// What a compositor is asked for (window, request) while this is done. It
    /// has these windows, all of them large.
    fn asked_for(windows: &'static [&str], done: impl FnOnce(&mut Screen)) -> Vec<(u64, u16)> {
        const MANAGER: u32 = 5;
        const FIRST: u32 = 0xff00_0000;
        let (ours, mut fake) = pair();
        let compositor = thread::spawn(move || {
            let (mut asked, mut echoes) = (Vec::new(), 0);
            let (mut small, mut front) = (None, None);
            while let Some((obj, op, args)) = fake.next() {
                if obj >= FIRST {
                    asked.push((u64::from(obj - FIRST) + 1, op));
                    match op {
                        1 => small = Some(obj),
                        4 => front = Some(obj),
                        _ => {}
                    }
                }
                if (obj, op) != (DISPLAY, 0) {
                    continue;
                }
                echoes += 1;
                let about = [("wl_seat", 7), (MANAGER_INTERFACE, 9)];
                for (interface, global) in about.into_iter().filter(|_| echoes == 1) {
                    fake.send(REGISTRY, 0, &[Arg::U(global), Arg::S(interface), Arg::U(3)]);
                }
                for (handle, app) in (FIRST..).zip(windows).filter(|_| echoes > 1) {
                    if echoes == 2 {
                        fake.send(MANAGER, 0, &[Arg::U(handle)]);
                        fake.send(handle, 1, &[Arg::S(app)]);
                    }
                    let states = [(small != Some(handle), 0), (front == Some(handle), 2)];
                    let states = states.iter().filter(|s| s.0).map(|s| s.1);
                    fake.send_array(handle, 4, &states.collect::<Vec<_>>());
                    fake.send(handle, 5, &[]);
                }
                fake.send(rd_u32(&args, 0).unwrap(), 0, &[Arg::U(1)]);
            }
            asked
        });
        let mut tv = Screen {
            windows: Some(Windows::on(ours, 0).unwrap()),
            ..Screen::default()
        };
        done(&mut tv);
        drop(tv);
        compositor.join().unwrap()
    }

    #[test]
    fn a_window_that_goes_meanwhile_leads_to_what_was_behind_it() {
        const SHOW: u16 = 4;
        let asked = asked_for(&["steam", "org.mozilla.firefox"], |tv| {
            let (steam, fox) = (window(1, "steam"), window(2, "org.mozilla.firefox"));
            let here = [in_front(steam.clone()), fox.clone()];
            let all = [in_front(window(9, "hl2_linux")), steam, fox];
            for all in [&here[..], &all[..]] {
                let apps = apps();
                let now = Now {
                    behind: true,
                    apps: &apps,
                    front: Some("steam"),
                    ..Now::default()
                };
                tv.desk.look(all, &now);
            }
            // Nobody has looked since the game has ended.
            tv.windows();
            assert!(tv.bring(9));
            // Nothing was behind this one.
            tv.desk.goes_to(2);
            assert!(tv.bring(2));
            assert!(!tv.bring(7));
        });
        assert_eq!(asked, [(1, SHOW), (2, SHOW)]);
    }

    #[test]
    fn one_that_says_late_that_it_is_small_gets_what_belongs_behind_it() {
        const SMALL: u16 = 1;
        const SHOW: u16 = 4;
        let look = |tv: &mut Screen, behind| {
            let all = tv.windows().unwrap();
            let now = Now {
                behind,
                apps: &apps(),
                ..Now::default()
            };
            tv.desk.look(&all, &now);
        };
        let windows = &["org.mozilla.firefox", "steam", "steam", SHELL];
        // CatosTV goes to it before the X server has said anything.
        let asked = asked_for(windows, |tv| {
            look(tv, false);
            tv.show(3);
            look(tv, true);
            tv.resize(3, Fit::Own(None));
            look(tv, true);
            tv.resize(3, Fit::Own(None));
        });
        let its = [(3, SHOW), (3, SMALL), (2, SHOW), (3, SHOW), (3, SMALL)];
        assert_eq!(asked, its);
        // By then CatosTV is in front again, and stays there.
        let asked = asked_for(windows, |tv| {
            look(tv, false);
            tv.show(3);
            tv.act(4, Act::Show);
            look(tv, false);
            tv.resize(3, Fit::Own(None));
        });
        assert_eq!(asked, [(3, SHOW), (4, SHOW), (3, SMALL)]);
        // It came by itself: what was in front before is behind it.
        let asked = asked_for(windows, |tv| {
            look(tv, true);
            tv.act(3, Act::Show);
            look(tv, true);
            tv.resize(3, Fit::Own(None));
        });
        assert_eq!(asked, [(3, SHOW), (3, SMALL)]);
    }

    #[test]
    fn a_small_window_that_comes_up_by_itself_gets_what_belongs_behind_it() {
        let (large, friends) = (window(1, "steam"), small(2, "steam"));
        let fox = window(3, "org.mozilla.firefox");
        let all = [in_front(large), friends.clone(), fox.clone()];
        let mut tv = Tv::new(&all, "steam");
        // The large one is closed: that leaves the small one over the browser.
        let left = [in_front(friends), fox];
        assert_eq!(tv.look(&left), [Event::Next(2)]);
        assert_eq!(tv.desk.under(2), Some(Under::Plain));
        tv.desk.goes_to(2);
        assert!(tv.look(&left).is_empty());
    }

    #[test]
    fn of_windows_that_open_together_the_last_one_is_gone_to() {
        let (splash, main) = (small(1, "gimp"), small(2, "gimp"));
        let mut tv = Tv::new(&[], "");
        (tv.behind, tv.front) = (false, None);
        let both = [main.clone(), splash];
        let news = tv.look(&both);
        assert_eq!(tv.desk.sift(news.clone()), [Event::Opened(2)]);
        // That one is a box with tools.
        tv.desk
            .hears(&[x11(&main, Some(Kind::Aside), [1400, 50, 200, 600])]);
        assert_eq!(tv.desk.sift(news), [Event::Opened(1)]);
        assert_eq!(tv.desk.sift(vec![Event::Next(2)]), [Event::Next(2)]);
    }

    #[test]
    fn an_app_that_has_only_a_box_with_tools_is_shown_all_the_same() {
        let box_ = small(1, "steam");
        let says = [x11(&box_, Some(Kind::Aside), [1400, 50, 200, 600])];
        let opened = |starting: Option<&str>| {
            let mut tv = Tv::new(&[], "");
            (tv.behind, tv.front) = (false, None);
            tv.starting = starting.map(str::to_string);
            let news = tv.look(std::slice::from_ref(&box_));
            tv.desk.hears(&says);
            (tv.desk.sift(news), tv.window_of("steam"))
        };
        assert_eq!(opened(Some("steam")), (vec![Event::Opened(1)], Some(1)));
        // It was open already, somewhere in the background.
        assert_eq!(opened(None), (vec![], None));
        assert_eq!(opened(Some("firefox")), (vec![], None));
    }

    #[test]
    fn a_message_in_the_corner_is_no_window_to_go_to() {
        let (front, toast) = (in_front(window(1, "steam")), small(2, "steam"));
        let mut tv = Tv::new(std::slice::from_ref(&front), "steam");
        tv.look(&[toast.clone(), front.clone()]);
        let aside = |tv: &Tv| {
            let all = tv.desk.open().iter().filter(|o| o.aside);
            all.map(|o| o.window.id).collect::<Vec<_>>()
        };
        assert!(aside(&tv).is_empty());
        tv.desk
            .hears(&[x11(&toast, Some(Kind::Aside), [3000, 900, 280, 120])]);
        assert_eq!(aside(&tv), [2]);
        tv.look(&[toast.clone(), front]);
        assert_eq!(aside(&tv), [2], "it stays one");
        let all = all_cards(&tv.desk);
        let windows = all.iter().filter(|c| matches!(c.place, Place::Window(_)));
        assert_eq!(windows.count(), 1);
        // With only that left, its app is over.
        let gone = [Event::Nothing {
            app: "steam".into(),
            minimized: false,
        }];
        assert_eq!(tv.look(&[in_front(toast)]), gone);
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
