//! The page "Running programs".

use super::super::programs::{Dialog, ProgramOption, program_options};
use super::*;
use crate::desk::{Card, Place};
use crate::flatpak::InstalledApp;
use crate::running::{Program, programs};
use crate::usage::AppUsage;

const YOUTUBE: usize = 1;
const STEAM: usize = 2;
const SPOTIFY: usize = 3;
const FIREFOX: usize = 5;

fn card(id: u64, entry: Option<usize>, name: &str) -> Card {
    Card {
        place: Place::Window(id),
        entry,
        name: name.into(),
        title: None,
        app: name.to_lowercase(),
        class: name.to_lowercase(),
        pid: None,
        from: None,
        with: vec![],
    }
}

fn unit(app: &str, pid: u32) -> Part {
    Part::Unit(format!("app-flatpak-{app}-{pid}.scope"))
}

/// A game out of Steam, two windows of a Firefox that a link has opened, a
/// game whose process nobody knows, and Spotify without a window. Besides,
/// VLC, a hidden app and Android.
fn world() -> Fixture {
    let mut f = Fixture::new();
    f.apps[STEAM].running = true;
    f.apps[SPOTIFY].running = true;
    f.apps[FIREFOX].entry.source = AppSource::Flatpak {
        app_id: "org.mozilla.firefox".into(),
    };
    f.apps[YOUTUBE].entry.source = AppSource::Android {
        package: "com.google.android.youtube.tv".into(),
    };
    let mut hidden = f.apps[0].clone();
    hidden.entry.id = "secret".into();
    hidden.entry.name = "Secret".into();
    hidden.running = true;
    f.sys.hidden_apps.push(hidden);
    f.sys.flatpaks.push(InstalledApp {
        id: "org.videolan.VLC".into(),
        name: "VLC".into(),
        version: String::new(),
        installation: "user".into(),
    });
    f.running.cards = vec![
        Card {
            from: Some(STEAM),
            pid: Some(70),
            ..card(2, None, "Half-Life 2")
        },
        Card {
            with: vec!["Half-Life 2".into()],
            ..card(1, Some(STEAM), "Steam")
        },
        card(3, Some(FIREFOX), "Firefox"),
        card(4, Some(FIREFOX), "Firefox"),
        Card {
            from: Some(STEAM),
            ..card(5, None, "Portal")
        },
        Card {
            place: Place::App("spotify".into()),
            ..card(0, Some(SPOTIFY), "Spotify")
        },
    ];
    f.running.usage.mem_total = 1000;
    f.running.usage.parts = [
        (Part::Own(70), 300),
        (Part::App("steam".into()), 50),
        (unit("org.mozilla.firefox", 9), 40),
        (Part::App("spotify".into()), 30),
        (unit("org.videolan.VLC", 8), 20),
        (unit("org.videolan.VLC", 11), 2),
        (Part::App("secret".into()), 10),
        (Part::App("catostv-files-player".into()), 9),
        // Android keeps YouTube ready.
        (Part::App("youtube".into()), 7),
        (Part::App(crate::android::SESSION_APP_ID.into()), 6),
        (Part::Android, 5),
        // A game that ended just now.
        (Part::Own(99), 4),
    ]
    .map(|(part, memory)| {
        (
            part,
            AppUsage {
                cpu: 1.0,
                memory,
                graphics: None,
            },
        )
    })
    .into();
    f
}

fn named<'a>(all: &'a [Program], name: &str) -> &'a Program {
    let program = all.iter().find(|p| p.name == name);
    program.unwrap_or_else(|| panic!("no {name}"))
}

fn open(f: &Fixture) -> Shell {
    let mut s = Shell::new();
    s.open_page(Page::Recents);
    s.top_focus = false;
    press(&mut s, f, &[Down, Right, Ok]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::Running(Dialog::Programs { index: 0, .. }))
    ));
    s
}

/// Down to this one in the list, and OK.
fn pick(s: &mut Shell, f: &Fixture, name: &str) {
    let all = programs(&f.ctx());
    let at = all.iter().position(|p| p.name == name).unwrap();
    press(s, f, &vec![Up; all.len()]);
    press(s, f, &vec![Down; at]);
    press(s, f, &[Ok]);
}

#[test]
fn everything_that_runs_is_there_once() {
    let f = world();
    let all = programs(&f.ctx());
    let memory = |p: &Program| p.uses.map(|u| u.memory);
    let list: Vec<(&str, Option<u64>)> = all.iter().map(|p| (&p.name[..], memory(p))).collect();
    assert_eq!(
        list,
        [
            ("Half-Life 2", Some(300)),
            ("Steam", Some(50)),
            ("Firefox", Some(40)),
            // (The same program.)
            ("Firefox", None),
            ("Portal", None),
            ("Spotify", Some(30)),
            ("Player", Some(9)),
            ("VLC", Some(22)),
            ("Android", Some(18)),
            ("Hidden apps", Some(10)),
            ("CatosTV and the system", Some(0)),
        ]
    );
    assert_eq!(named(&all, "VLC").parts.len(), 2);
    let keys: std::collections::BTreeSet<&str> = all.iter().map(|p| &p.key[..]).collect();
    assert_eq!(keys.len(), all.len());
    // What a hidden app is called, nobody says.
    assert!(!format!("{all:?}").contains("Secret"));
}

#[test]
fn what_can_be_done_with_each() {
    use ProgramOption::*;
    let f = world();
    let all = programs(&f.ctx());
    let can = |name: &str| program_options(named(&all, name), &f.ctx());
    for name in ["Half-Life 2", "Steam", "Firefox", "Spotify"] {
        assert_eq!(can(name), [Show, Close, Stop, Back], "{name}");
    }
    // Nobody knows its process: it goes with Steam.
    assert_eq!(can("Portal"), [Show, Close, StopFrom(STEAM), Back]);
    assert_eq!(can("VLC"), [Close, Stop, Back]);
    assert_eq!(can("Android"), [RestartAndroid, Back]);
    assert_eq!(can("CatosTV and the system"), [Back]);
}

#[test]
fn a_program_is_shown_closed_or_stopped() {
    let f = world();
    let firefox = || vec![unit("org.mozilla.firefox", 9)];
    let vlc = || vec![unit("org.videolan.VLC", 11), unit("org.videolan.VLC", 8)];
    for (name, [show, close, stop]) in [
        (
            "Half-Life 2",
            [
                Effect::ShowWindow(2),
                Effect::CloseWindow(2),
                Effect::StopProgram(vec![Part::Own(70)]),
            ],
        ),
        (
            "Steam",
            [
                Effect::ShowWindow(1),
                Effect::Close(STEAM),
                Effect::StopApp(STEAM),
            ],
        ),
        (
            "Firefox",
            [
                Effect::ShowWindow(3),
                Effect::CloseWindow(3),
                Effect::StopProgram(firefox()),
            ],
        ),
        (
            "Portal",
            [
                Effect::ShowWindow(5),
                Effect::CloseWindow(5),
                Effect::StopApp(STEAM),
            ],
        ),
    ] {
        let mut s = open(&f);
        for (down, effect) in [(1, close), (2, stop)] {
            pick(&mut s, &f, name);
            press(&mut s, &f, &vec![Down; down]);
            assert_eq!(press(&mut s, &f, &[Ok]), [effect], "{name}");
            // The list stays for the next one.
            assert!(matches!(
                s.overlay(),
                Some(Overlay::Running(Dialog::Programs { .. }))
            ));
        }
        pick(&mut s, &f, name);
        assert_eq!(press(&mut s, &f, &[Ok]), [show], "{name}");
        assert!(s.overlay().is_none());
    }
    let mut s = open(&f);
    pick(&mut s, &f, "VLC");
    assert_eq!(press(&mut s, &f, &[Ok]), [Effect::CloseProgram(vlc())]);
    pick(&mut s, &f, "VLC");
    assert_eq!(press(&mut s, &f, &[Down, Ok]), [Effect::StopProgram(vlc())]);
    pick(&mut s, &f, "Android");
    assert_eq!(press(&mut s, &f, &[Ok]), [Effect::AndroidRestart]);
    // Nothing can be done with the system.
    pick(&mut s, &f, "CatosTV and the system");
    assert!(matches!(
        s.overlay(),
        Some(Overlay::Running(Dialog::Programs { .. }))
    ));
}

#[test]
fn hidden_apps_are_closed_behind_their_pin() {
    use crate::hidden_apps::Goal;
    let mut f = world();
    f.prefs.hidden_pin_hash = Some("encoded".into());
    let mut s = open(&f);
    pick(&mut s, &f, "Hidden apps");
    assert!(matches!(
        s.overlay(),
        Some(Overlay::HiddenPin(pin)) if pin.goal == Goal::Browse
    ));
    s.overlays.push(Overlay::HiddenApps { index: 0 });
    assert_eq!(
        press(&mut s, &f, &[Options, Down, Ok]),
        [Effect::CloseHiddenApp("secret".into())]
    );
    // One that doesn't run can't be closed.
    f.sys.hidden_apps[0].running = false;
    assert_eq!(
        press(&mut s, &f, &[Options, Down, Ok]),
        [Effect::UnhideApp("secret".into())]
    );
}

#[test]
fn a_hidden_apps_player_is_a_hidden_app() {
    use crate::apps::{FILES_COMMAND, FIN_COMMAND};
    use crate::playback::Source;
    for (command, source) in [
        (FIN_COMMAND, Source::Catfyn),
        (FILES_COMMAND, Source::Player),
    ] {
        let mut f = Fixture::new();
        let uses = AppUsage {
            cpu: 1.0,
            memory: 300,
            graphics: None,
        };
        f.running.usage.parts = [(Part::App(source.window().into()), uses)].into();
        let names = |f: &Fixture| -> Vec<String> {
            let all = programs(&f.ctx()).into_iter();
            all.map(|p| p.name).collect()
        };
        assert_eq!(names(&f), [source.label()]);
        let mut app = f.apps[0].clone();
        app.entry.command = command.into();
        f.sys.hidden_apps.push(app);
        assert_eq!(names(&f), ["Hidden apps"]);
    }
}

#[test]
fn the_focus_stays_on_its_program() {
    let mut f = world();
    let mut s = open(&f);
    let on = |s: &Shell, f: &Fixture| match s.overlay() {
        Some(Overlay::Running(Dialog::Programs { index, .. })) => {
            programs(&f.ctx())[*index].name.clone()
        }
        other => panic!("{other:?}"),
    };
    press(&mut s, &f, &[Down, Down]);
    assert_eq!(on(&s, &f), "Firefox");
    // The game ends, and another window comes.
    f.running.cards[0] = card(8, None, "Updater");
    f.running.cards.insert(0, card(9, None, "News"));
    s.clamp(&f.ctx());
    assert_eq!(on(&s, &f), "Firefox");
    // What is shown of one that ends goes, too.
    press(&mut s, &f, &[Ok]);
    f.running.cards.retain(|c| c.name != "Firefox");
    s.clamp(&f.ctx());
    assert_eq!(on(&s, &f), "Portal");
    // Nothing but the system is left.
    f.running.cards.clear();
    f.running.usage.parts.clear();
    s.clamp(&f.ctx());
    assert_eq!(on(&s, &f), "CatosTV and the system");
}

#[test]
fn a_window_that_does_not_close_is_shown() {
    let f = world();
    let still = |s: &Shell| match s.overlay() {
        Some(Overlay::Running(Dialog::Program { key, still, .. })) => *still && key == "window 2",
        _ => false,
    };
    let mut s = Shell::new();
    s.still_open(2, &f.ctx());
    assert!(!still(&s), "Home is not where it was closed");
    s.open_page(Page::Recents);
    s.top_focus = false;
    s.still_open(7, &f.ctx());
    assert!(s.overlay().is_none(), "it has closed");
    s.still_open(2, &f.ctx());
    assert!(still(&s));
    assert_eq!(press(&mut s, &f, &[Ok]), [Effect::ShowWindow(2)]);
    // Not over another question.
    press(&mut s, &f, &[Down, Ok]);
    let mut s = open(&f);
    pick(&mut s, &f, "Steam");
    s.still_open(2, &f.ctx());
    assert!(!still(&s));
    press(&mut s, &f, &[Back]);
    s.still_open(2, &f.ctx());
    assert!(still(&s));
}

#[test]
fn what_everything_uses_is_measured_while_it_is_to_be_seen() {
    let f = world();
    let mut s = open(&f);
    assert!(s.shows_usage());
    pick(&mut s, &f, "Steam");
    assert!(s.shows_usage());
    s.go_home();
    assert!(!s.shows_usage());
    // From Settings, too.
    open_settings(&mut s, &f, Category::Apps);
    assert!(!s.shows_usage());
    let rows = s.settings_rows(&f.ctx());
    s.settings_row = rows
        .iter()
        .position(|r| r.id == RowId::RunningPrograms)
        .unwrap();
    s.settings_rows_focus = true;
    press(&mut s, &f, &[Ok]);
    assert!(s.shows_usage());
    press(&mut s, &f, &[Back]);
    assert_eq!((s.page, s.overlay().is_none()), (Page::Settings, true));
}
