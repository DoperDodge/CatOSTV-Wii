//! The pages with long lists, under a hand or a mouse.

use super::preview::{Stage, view};
use super::shell::{self as screen, hit_test};
use crate::scroll::By;
use catostv_core::apps::{AppEntry, AppSource};
use catostv_core::desk;
use catostv_core::display::DisplayPrefs;
use catostv_core::files::{self, Files};
use catostv_core::fin::{Fin, HomeData, Media, Row, Screen};
use catostv_core::input::Action::{self, Down, Left, OkLong, Right};
use catostv_core::installer::Scan;
use catostv_core::jellyfin::{Account, Item};
use catostv_core::prefs::UiPrefs;
use catostv_core::running::Running;
use catostv_core::settings::{AppView, Category, ShellContext, SystemSnapshot};
use catostv_core::shell::{Effect, Page, STORE_CATS, Shell, StoreCat, Target};
use eframe::egui::{Rect, pos2};

struct World {
    shell: Shell,
    apps: Vec<AppView>,
    sys: SystemSnapshot,
    prefs: UiPrefs,
    display: DisplayPrefs,
    media: Media,
    running: Running,
    stage: Stage,
    hits: Vec<(Rect, Target)>,
}

impl World {
    /// Thirty apps, and every fifth of them runs.
    fn new() -> Self {
        let app = |i: usize| AppView {
            entry: AppEntry {
                id: format!("app-{i}"),
                name: format!("App {i}"),
                subtitle: String::new(),
                icon: "play".into(),
                accent: "red".into(),
                command: String::new(),
                singleton: true,
                icon_path: None,
                source: AppSource::Configured,
            },
            installed: true,
            running: i.is_multiple_of(5),
        };
        let apps: Vec<AppView> = (0..30).map(app).collect();
        Self {
            shell: Shell::new(),
            running: Running {
                cards: desk::cards(&[], &[], &[], &apps),
                ..Running::default()
            },
            apps,
            sys: SystemSnapshot {
                appliance: true,
                flatpak_available: true,
                wifi_on: Some(true),
                ..SystemSnapshot::default()
            },
            prefs: UiPrefs::default(),
            display: DisplayPrefs::default(),
            media: Media::default(),
            stage: Stage::new(),
            hits: Vec::new(),
        }
    }

    fn with<R>(&mut self, f: impl FnOnce(&mut Shell, &ShellContext) -> R) -> R {
        let mut shell = std::mem::take(&mut self.shell);
        let ctx = ShellContext {
            apps: &self.apps,
            sys: &self.sys,
            prefs: &self.prefs,
            display: &self.display,
            media: &self.media,
            running: &self.running,
        };
        let r = f(&mut shell, &ctx);
        shell.clamp(&ctx);
        self.shell = shell;
        r
    }

    /// Something moved the selection: let the page come to rest.
    fn rest(&mut self, by: By) {
        self.pass(3.0, by);
    }

    fn pass(&mut self, secs: f64, by: By) {
        let ctx = ShellContext {
            apps: &self.apps,
            sys: &self.sys,
            prefs: &self.prefs,
            display: &self.display,
            media: &self.media,
            running: &self.running,
        };
        self.hits = self.stage.play(secs, |c, now| {
            let mut c = c.clone();
            c.by = by;
            view(&self.shell, &ctx, now, |v| screen::draw(&c, v));
        });
    }

    fn press(&mut self, actions: &[Action], by: By) {
        for a in actions {
            self.with(|shell, ctx| shell.handle(*a, ctx));
            self.rest(by);
        }
    }

    fn place(&self, t: Target) -> Option<Rect> {
        let all = || self.hits.iter().filter(|(_, on)| on.whole() == t);
        all().map(|(r, _)| *r).reduce(|a, b| a.union(b))
    }
}

fn items(n: usize) -> Vec<Item> {
    let item = |i: usize| Item {
        id: format!("item-{i}"),
        name: format!("Film {i}"),
        kind_raw: "Movie".into(),
        ..Item::default()
    };
    (0..n).map(item).collect()
}

fn catfyn(screen: Option<Screen>) -> World {
    let mut w = World::new();
    w.media.accounts.list.push(Account::default());
    let mut f = Fin::open(&w.media.accounts).0;
    f.on_home(Ok(HomeData {
        resume: items(12),
        next_up: items(12),
        libraries: items(3),
        latest: vec![("Films".into(), items(20)), ("Shows".into(), items(20))],
    }));
    f.stack.extend(screen);
    w.shell.fin = Some(f);
    w
}

/// Every page with a list that can be longer than the screen, scrolled by the
/// arrows first.
fn pages() -> Vec<(String, World)> {
    let mut all = Vec::new();
    let mut add = |name: &str, mut w: World, arrows: &[Action]| {
        w.rest(By::Arrows);
        w.press(arrows, By::Arrows);
        all.push((name.to_string(), w));
    };
    add("home", World::new(), &[Right; 9]);
    let mut w = World::new();
    for (title, n) in [("Continue watching", 9), ("Films", 20), ("Shows", 20)] {
        w.media.home.push(Row {
            title: title.into(),
            items: items(n),
            libraries: false,
        });
    }
    add("home-films", w, &[Right, Right]);
    for (page, name) in [(Page::Recents, "recents"), (Page::Apps, "apps")] {
        let mut w = World::new();
        w.shell.page = page;
        add(name, w, &[Right; 3]);
    }
    for (cat, name) in [(StoreCat::Featured, "store"), (StoreCat::Play, "games")] {
        let mut w = World::new();
        w.shell.page = Page::Store;
        w.shell.store_cat = STORE_CATS.iter().position(|c| *c == cat).unwrap();
        add(name, w, &[Right, Down]);
    }
    for (i, cat) in Category::ALL.iter().enumerate() {
        let mut w = World::new();
        w.shell.page = Page::Settings;
        w.shell.settings_cat = i;
        let rows = w.with(|shell, ctx| shell.settings_rows(ctx).len());
        if rows > 8 {
            add(cat.title(), w, &[[Right].as_slice(), &[Down; 8]].concat());
        }
    }
    let entry = |i: usize| files::Entry {
        name: format!("Folder {i}"),
        path: format!("/media/{i}"),
        kind: files::Kind::Folder,
        size: 0,
    };
    let mut w = World::new();
    let mut f = Files::open(vec![entry(0)]).0;
    f.on_listed("/media/0", Ok((1..40).map(entry).collect()));
    w.shell.files = Some(f);
    add("files", w, &[Down; 12]);

    add("catfyn", catfyn(None), &[Down, Right]);
    let library = Screen::Library {
        lib: Item::default(),
        items: Scan::Done(items(40)),
        index: 0,
    };
    add("catfyn-library", catfyn(Some(library)), &[Down]);
    let series = Screen::Series {
        series: Item::default(),
        seasons: Scan::Done(items(2)),
        season: 0,
        episodes: Scan::Done(items(20)),
        in_episodes: true,
        index: 0,
    };
    add("catfyn-series", catfyn(Some(series)), &[Down; 6]);
    all
}

#[test]
fn what_is_pointed_at_stays_under_the_pointer() {
    for (name, mut w) in pages() {
        // What is whole first: nothing has moved the page since the arrows.
        let edge = Rect::from_min_max(pos2(1.0, 1.0), pos2(1279.0, 719.0));
        let (whole, cut): (Vec<_>, Vec<_>) =
            (w.hits.iter().copied()).partition(|(r, _)| edge.contains_rect(*r));
        let (mut stayed, mut came) = (0, 0);
        for (_, on) in whole.into_iter().chain(cut) {
            let t = on.whole();
            let Some(before) = w.place(t) else { continue };
            let at = before.center();
            let there = hit_test(&w.hits, at).map(Target::whole) == Some(t);
            if !there || w.shell.turns_page(t) || t == Target::Outside {
                continue;
            }
            w.with(|shell, ctx| shell.pointer(t, false, ctx));
            w.rest(By::Pointing);
            let after = w
                .place(t)
                .unwrap_or_else(|| panic!("{name}: {t:?} has gone"));
            if hit_test(&w.hits, at).map(Target::whole) == Some(t) {
                stayed += 1;
            } else {
                // It was cut off, and now there is more of it to see.
                assert!(
                    after.area() > before.area() + 1.0,
                    "{name}: {t:?} went from {before:?} to {after:?}"
                );
                came += 1;
            }
            w.rest(By::Pointing);
            assert_eq!(w.place(t), Some(after), "{name}: {t:?} does not rest");
        }
        println!("{name}: {stayed} stayed, {came} came into view");
        assert!(stayed > 3, "{name}: only {stayed}");
    }
}

#[test]
fn a_row_goes_along_with_the_hand_that_holds_it() {
    let mut w = World::new();
    w.rest(By::Arrows);
    // From its very beginning on.
    for (way, i) in [(Right, 0), (Right, 1), (Right, 2), (Left, 2), (Left, 1)] {
        let next = Target::Rail(if way == Right { i + 1 } else { i });
        let before = w.place(Target::Rail(if way == Right { i } else { i + 1 }));
        w.press(&[way], By::Taking);
        let (before, after) = (before.unwrap(), w.place(next).unwrap());
        assert!((before.left() - after.left()).abs() < 1.0, "{way:?} {i}");
    }
}

#[test]
fn a_picked_up_app_stays_under_the_pointer() {
    let mut w = World::new();
    w.press(&[Right, OkLong], By::Arrows);
    assert!(w.shell.moving);
    let name = |w: &World, i: usize| w.apps[i].entry.name.clone();
    for to in [3, 2, 4, 0, 1] {
        let at = w.place(Target::Rail(to)).unwrap().center();
        let effects = w.with(|shell, ctx| shell.pointer(Target::Rail(to), false, ctx));
        let [Effect::MoveApp { from, to }] = effects[..] else {
            panic!("{effects:?}");
        };
        catostv_core::apps::carry(&mut w.apps, from, to);
        // Nor do those that make room for it get there on their way.
        for _ in 0..30 {
            w.pass(0.05, By::Pointing);
            assert_eq!(hit_test(&w.hits, at), Some(Target::Rail(to)));
        }
        assert_eq!(name(&w, to), "App 1");
    }
}

/// Each of these answers where it is drawn, and a place between two of them
/// belongs to the dialog.
fn answers(w: &World, all: &[Target], what: &str) {
    for t in all {
        let at = w.place(*t).unwrap_or_else(|| panic!("{what}: no {t:?}"));
        assert_eq!(hit_test(&w.hits, at.center()), Some(*t), "{what}");
    }
}

fn keys(osk: &catostv_core::osk::Osk) -> Vec<Target> {
    let row = |(r, keys): (usize, Vec<_>)| (0..keys.len()).map(move |k| Target::OverlayKey(r, k));
    osk.rows().into_iter().enumerate().flat_map(row).collect()
}

#[test]
fn a_hand_reaches_all_of_files_dialogs() {
    use catostv_core::files::{Entry, FileOption, FilesMenu, Kind};
    let mut w = World::new();
    let entry = |name: &str, kind| Entry {
        name: name.into(),
        path: format!("/{name}"),
        kind,
        size: 1,
    };
    let (mut files, _) = Files::open(vec![entry("Home", Kind::Folder)]);
    files.on_listed("/Home", Ok(vec![entry("cat.jpg", Kind::Image)]));
    w.shell.files = Some(files);
    w.press(&[Right, Action::Options], By::Arrows);
    let options = w.shell.files.as_ref().unwrap().options();
    assert!(options.len() > 5, "{options:?}");
    let item = |n: usize| (0..n).map(Target::Item).collect::<Vec<_>>();
    answers(&w, &item(options.len()), "options");

    let choose = |w: &mut World, o: FileOption| {
        let k = options.iter().position(|x| *x == o).unwrap();
        w.with(|shell, ctx| shell.pointer(Target::Item(k), true, ctx));
        w.rest(By::Arrows);
    };
    choose(&mut w, FileOption::Delete);
    answers(&w, &item(2), "delete");
    let (a, b) = (w.place(Target::Item(0)), w.place(Target::Item(1)));
    let between = a
        .unwrap()
        .right_center()
        .lerp(b.unwrap().left_center(), 0.5);
    assert_eq!(hit_test(&w.hits, between), None);

    w.press(&[Action::Back, Action::Options], By::Arrows);
    choose(&mut w, FileOption::Rename);
    let menu = &w.shell.files.as_ref().unwrap().menu;
    let Some(FilesMenu::Edit(edit)) = menu else {
        panic!("{menu:?}")
    };
    answers(&w, &keys(&edit.osk), "a name");
}

#[test]
fn a_hand_reaches_catfyns_keys_and_menu() {
    use catostv_core::fin::ACCOUNT_OPTIONS;
    let mut w = World::new();
    let (fin, _) = Fin::open(&w.media.accounts);
    w.shell.fin = Some(fin);
    w.press(&[Down; 4], By::Arrows);
    w.press(&[Action::Ok], By::Arrows);
    let Some(Screen::Address { osk, .. }) = w.shell.fin.as_ref().unwrap().screen() else {
        panic!("not where an address is typed")
    };
    answers(&w, &keys(osk), "address");

    w.media.accounts.add(Account {
        server: "http://tv:8096".into(),
        user_id: "one".into(),
        token: "t".into(),
        ..Account::default()
    });
    let (mut fin, _) = Fin::open(&w.media.accounts);
    fin.on_home(Ok(HomeData::default()));
    w.shell.fin = Some(fin);
    w.press(&[Action::Ok, Action::Ok], By::Arrows);
    assert!(w.shell.fin.as_ref().unwrap().has_menu());
    let all: Vec<Target> = (0..ACCOUNT_OPTIONS.len()).map(Target::Item).collect();
    answers(&w, &all, "account");
}
