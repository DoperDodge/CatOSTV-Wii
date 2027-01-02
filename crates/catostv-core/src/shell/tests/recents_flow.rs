//! Recents: switching to and closing what is open.

use super::super::programs::Dialog;
use super::*;
use crate::desk::{self, Desk, Now};
use crate::windows::Window;

/// Apps that run without a window.
fn run(f: &mut Fixture, apps: &[usize]) {
    for (i, app) in f.apps.iter_mut().enumerate() {
        app.running = apps.contains(&i);
    }
    f.running.cards = desk::cards(&[], &[], &[], &f.apps);
}

fn window(id: u64, app_id: &str) -> Window {
    Window {
        id,
        app_id: app_id.into(),
        title: format!("{app_id} {id}"),
        ..Window::default()
    }
}

const YOUTUBE: usize = 1;
const STEAM: usize = 2;
const FIREFOX: usize = 5;

/// Firefox has two windows, and a game out of Steam is on top of them.
fn with_windows() -> (Fixture, impl FnMut(&mut Fixture, &[Window])) {
    let mut f = Fixture::new();
    for i in [STEAM, FIREFOX] {
        f.apps[i].running = true;
    }
    let apps: Vec<desk::App> = [("steam", "steam"), ("firefox", "org.mozilla.firefox")]
        .map(|(id, name)| desk::App {
            id: id.into(),
            names: vec![name.into()],
            ..desk::App::default()
        })
        .into();
    let mut desk = Desk::default();
    let mut look = move |f: &mut Fixture, all: &[Window]| {
        desk.look(
            all,
            &Now {
                behind: true,
                apps: &apps,
                front: Some("steam"),
                ..Now::default()
            },
        );
        f.running.cards = desk::cards(desk.open(), desk.used(), &apps, &f.apps);
    };
    look(&mut f, &before());
    look(&mut f, &all());
    (f, look)
}

fn before() -> Vec<Window> {
    vec![
        window(1, "steam"),
        window(3, "org.mozilla.firefox"),
        window(4, "org.mozilla.firefox"),
    ]
}

fn all() -> Vec<Window> {
    [vec![window(2, "Half-Life")], before()].concat()
}

fn middle<'a>(s: &Shell, f: &'a Fixture) -> &'a str {
    &f.running.cards[s.recents.card].name
}

fn open(f: &Fixture) -> Shell {
    let mut s = Shell::new();
    press(&mut s, f, &[Up, Right, Ok]);
    assert_eq!(s.page, Page::Recents);
    s
}

#[test]
fn recents_resume_close_and_close_all() {
    let mut f = Fixture::new();
    run(&mut f, &[1, 3]);
    let mut s = open(&f);
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::Resume(1)]);
    assert_eq!(press(&mut s, &f, &[Right, Up, Ok]), vec![Effect::Close(3)]);
    assert_eq!(s.recents.on, InRecents::Card);
    // Right stops at the last card (Close all is not in the row).
    assert!(press(&mut s, &f, &[Right]).is_empty());
    assert_eq!(s.recents.card, 1);
    // Card → Down → Close all.
    assert_eq!(
        press(&mut s, &f, &[Down, Ok]),
        vec![Effect::Close(1), Effect::Close(3)]
    );
    // Up from Close all returns to the card.
    press(&mut s, &f, &[Up]);
    assert_eq!((s.recents.card, s.recents.on), (1, InRecents::Card));
    // Card → X → top bar.
    press(&mut s, &f, &[Up, Up]);
    assert!(s.top_focus);
    // Mouse: the X of card 0.
    s.top_focus = false;
    assert_eq!(
        s.pointer(Target::RecentClose(0), true, &f.ctx()),
        vec![Effect::Close(1)]
    );
    // Nothing open: what runs besides is still there.
    run(&mut f, &[]);
    s.top_focus = false;
    assert!(press(&mut s, &f, &[Ok]).is_empty());
    assert!(matches!(s.overlay(), Some(Overlay::Running(_))));
    press(&mut s, &f, &[Back]);
    // When nothing is running (e.g. after clearing apps from recents),
    // ESC / Back takes us back to Home.
    assert_eq!(s.page, Page::Recents);
    press(&mut s, &f, &[Back]);
    assert_eq!(s.page, Page::Home);
    assert!(!s.top_focus);
}

#[test]
fn recents_esc_after_clearing_apps_goes_home() {
    let mut f = Fixture::new();
    run(&mut f, &[1]);
    let mut s = Shell::new();
    s.open_page(Page::Recents);
    s.top_focus = false;
    // Down to Close all, Ok to close.
    let effects = press(&mut s, &f, &[Down, Ok]);
    assert_eq!(effects, vec![Effect::Close(1)]);
    run(&mut f, &[]);
    // After clearing apps from recents, typing ESC (Back) takes us back to Home.
    press(&mut s, &f, &[Back]);
    assert_eq!(s.page, Page::Home);
    assert!(!s.top_focus);
}

#[test]
fn every_window_can_be_gone_to_and_closed() {
    let (f, _) = with_windows();
    let mut s = open(&f);
    assert_eq!(middle(&s, &f), "Half-Life 2");
    assert_eq!(press(&mut s, &f, &[Ok]), [Effect::ShowWindow(2)]);
    // The game's window only: Steam stays.
    assert_eq!(press(&mut s, &f, &[Up, Ok]), [Effect::CloseWindow(2)]);
    assert!(s.overlay().is_none());
    press(&mut s, &f, &[Right]);
    assert_eq!(middle(&s, &f), "Steam");
    assert_eq!(press(&mut s, &f, &[Ok]), [Effect::ShowWindow(1)]);
    // One window of Firefox, which has another one.
    press(&mut s, &f, &[Right]);
    assert_eq!(middle(&s, &f), "Firefox");
    assert_eq!(press(&mut s, &f, &[Up, Ok]), [Effect::CloseWindow(3)]);
}

#[test]
fn a_launcher_that_takes_its_game_along_is_asked_about() {
    let (mut f, mut look) = with_windows();
    let mut s = open(&f);
    assert!(press(&mut s, &f, &[Right, Up, Ok]).is_empty());
    let Some(Overlay::Running(Dialog::CloseWith { card, index: 0 })) = s.overlay() else {
        panic!("{:?}", s.overlay());
    };
    assert_eq!(card.with, ["Half-Life 2"]);
    // Cancel is what OK does here.
    assert!(press(&mut s, &f, &[Ok]).is_empty());
    assert!(s.overlay().is_none());
    assert_eq!(
        press(&mut s, &f, &[Up, Ok, Right, Ok]),
        [Effect::Close(STEAM)]
    );
    assert!(s.overlay().is_none());
    // Once the game is over there is nothing to ask.
    look(&mut f, &before());
    s.recents = Default::default();
    assert_eq!(middle(&s, &f), "Steam");
    assert_eq!(press(&mut s, &f, &[Up, Ok]), [Effect::Close(STEAM)]);
}

/// Another app is uninstalled while it asks: now Steam has its place.
#[test]
fn the_question_is_about_the_same_app_when_the_list_changes() {
    let (mut f, mut look) = with_windows();
    let mut s = open(&f);
    press(&mut s, &f, &[Right, Up, Ok]);
    f.apps.remove(YOUTUBE);
    look(&mut f, &all());
    assert_eq!(press(&mut s, &f, &[Right, Ok]), [Effect::Close(STEAM - 1)]);
    // Steam ends by itself: there is nothing to ask any more.
    press(&mut s, &f, &[Up, Ok]);
    assert!(s.overlay().is_some());
    f.running.cards.retain(|c| c.name != "Steam");
    s.clamp(&f.ctx());
    assert!(s.overlay().is_none());
}

#[test]
fn the_menu_of_an_app_stays_that_apps() {
    let f = Fixture::new();
    let mut s = Shell::new();
    let menu = |s: &Shell| match s.overlay() {
        Some(Overlay::AppOptions { app, .. }) => Some(*app),
        _ => None,
    };
    s.open_app_options(STEAM, &f.ctx(), false);
    // One before it goes, and it comes back.
    s.follow_apps(|i| (i != YOUTUBE).then(|| i - usize::from(i > YOUTUBE)));
    assert_eq!(menu(&s), Some(STEAM - 1));
    s.follow_apps(|i| Some(i + usize::from(i >= YOUTUBE)));
    assert_eq!(menu(&s), Some(STEAM));
    s.follow_apps(|i| (i != STEAM).then_some(i));
    assert_eq!(menu(&s), None);
}

#[test]
fn the_buttons_under_the_cards_lie_side_by_side() {
    let (f, _) = with_windows();
    let mut s = open(&f);
    press(&mut s, &f, &[Down, Right]);
    assert_eq!(s.recents.on, InRecents::Programs);
    press(&mut s, &f, &[Right, Left]);
    assert_eq!(s.recents.on, InRecents::CloseAll);
    press(&mut s, &f, &[Right, Up]);
    assert_eq!(s.recents.on, InRecents::Card);
    assert!(press(&mut s, &f, &[Down, Right, Ok]).is_empty());
    assert!(matches!(
        s.overlay(),
        Some(Overlay::Running(Dialog::Programs { .. }))
    ));
}

#[test]
fn close_all_closes_games_before_their_launchers() {
    let (f, _) = with_windows();
    let mut s = open(&f);
    assert_eq!(
        press(&mut s, &f, &[Down, Ok]),
        [
            Effect::CloseWindow(2),
            Effect::Close(STEAM),
            Effect::Close(FIREFOX)
        ]
    );
}

#[test]
fn a_program_that_catostv_has_not_started_is_asked_to_close() {
    // Firefox for a link in some app: nothing here could end it.
    let (mut f, mut look) = with_windows();
    f.apps[FIREFOX].running = false;
    look(&mut f, &[window(3, "org.mozilla.firefox")]);
    let mut s = open(&f);
    assert_eq!(press(&mut s, &f, &[Up, Ok]), [Effect::CloseWindow(3)]);
}

#[test]
fn the_card_in_the_middle_stays_there() {
    let (mut f, mut look) = with_windows();
    let mut s = open(&f);
    press(&mut s, &f, &[Right]);
    assert_eq!(middle(&s, &f), "Steam");
    // Another window comes, and is the first card.
    look(&mut f, &[vec![window(7, "updater")], all()].concat());
    s.clamp(&f.ctx());
    assert_eq!(middle(&s, &f), "Steam");
    // It closes: what comes after it is in the middle.
    let rest: Vec<Window> = all().into_iter().filter(|w| w.id != 1).collect();
    f.apps[STEAM].running = false;
    look(&mut f, &rest);
    s.clamp(&f.ctx());
    assert_eq!(middle(&s, &f), "Firefox");
    // "Close all" keeps the focus, whatever comes.
    press(&mut s, &f, &[Down]);
    look(&mut f, &all());
    s.clamp(&f.ctx());
    assert_eq!(s.recents.on, InRecents::CloseAll);
}

#[test]
fn a_card_has_its_apps_options() {
    let (f, _) = with_windows();
    let mut s = open(&f);
    press(&mut s, &f, &[Right, Options]);
    assert!(
        matches!(s.overlay(), Some(Overlay::AppOptions { app: STEAM, .. })),
        "{:?}",
        s.overlay()
    );
    press(&mut s, &f, &[Back, OkLong]);
    assert!(matches!(s.overlay(), Some(Overlay::AppOptions { .. })));
}
