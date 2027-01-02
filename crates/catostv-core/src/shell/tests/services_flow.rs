//! Store → Streaming services.

use super::*;
use crate::providers::website::{self, Added};
use crate::providers::{PROVIDERS, Provider, Status, by_id, record::Test};
use crate::shell::services::{self, *};
use std::path::Path;

/// A TV with Android and Google Play, and nothing of a service yet.
fn fixture() -> Fixture {
    let mut f = Fixture::new();
    f.sys.appliance = true;
    f.sys.android.installed = true;
    f.sys.android.initialized = true;
    f.sys.android_image = Some("atv16-gapps".into());
    f
}

fn service(id: &str) -> &'static Provider {
    by_id(id).unwrap()
}

fn page(id: &str, f: &Fixture) -> Shell {
    let mut s = Shell::new();
    s.open_page(Page::Store);
    s.open_store_app(StoreItem::from_service(service(id)));
    s.clamp(&f.ctx());
    s
}

/// What is open: the service, which page or question, the focused button.
fn open(s: &Shell) -> Option<(&'static str, ServiceView, usize)> {
    match s.overlay() {
        Some(Overlay::Service {
            service,
            view,
            index,
        }) => Some((service.id, *view, *index)),
        _ => None,
    }
}

/// The buttons, as their route's place and label.
fn labels(id: &str, f: &Fixture) -> Vec<(usize, &'static str)> {
    services::buttons(service(id), &f.ctx())
        .into_iter()
        .map(|(card, b)| (card, b.label()))
        .collect()
}

fn hints(id: &str, f: &Fixture) -> Vec<Option<&'static str>> {
    services::cards(service(id), &f.ctx())
        .into_iter()
        .map(|c| c.hint)
        .collect()
}

/// Add the website as the shell does.
fn add_website(f: &mut Fixture, id: &str, running: bool) -> usize {
    f.prefs.add_website(Added {
        id: id.into(),
        widevine: true,
    });
    f.apps.push(AppView {
        entry: website::entry(service(id), Path::new("/home/catostv")).unwrap(),
        installed: true,
        running,
    });
    f.apps.len() - 1
}

fn add_android(f: &mut Fixture, package: &str) -> usize {
    let mut app = f.apps[0].clone();
    app.entry.id = format!("android-{}", apps::slug(package));
    app.entry.source = AppSource::Android {
        package: package.into(),
    };
    f.apps.push(app);
    f.apps.len() - 1
}

#[test]
fn the_store_has_a_section_for_them_that_needs_no_flatpak() {
    let f = fixture();
    let mut s = Shell::new();
    s.open_page(Page::Store);
    press(&mut s, &f, &[Action::Down, Action::Down]);
    assert_eq!(s.current_store_cat(), StoreCat::Services);
    let names: Vec<_> = s
        .store_items(&f.ctx())
        .into_iter()
        .map(|i| i.name)
        .collect();
    let all: Vec<_> = PROVIDERS.iter().map(|p| p.name).collect();
    assert_eq!(names, all);
    // Its page opens at once: nothing is looked up anywhere.
    assert!(press(&mut s, &f, &[Action::Right, Action::Right, Action::Ok]).is_empty());
    assert_eq!(open(&s), Some(("netflix", ServiceView::Page, 0)));
    press(&mut s, &f, &[Action::Back]);
    assert_eq!((open(&s), s.page, s.store_index), (None, Page::Store, 1));
}

#[test]
fn a_way_the_service_rules_out_has_no_button() {
    let mut f = fixture();
    assert!(labels("disney-plus", &f).is_empty());
    assert_eq!(labels("netflix", &f), [(1, "Add")]);
    assert_eq!(labels("hulu", &f), [(0, "Google Play")]);
    // Not even when the app got onto the TV some other way: it stays an app
    // under Apps, but nothing here says it is supported.
    add_android(&mut f, "com.netflix.ninja");
    assert_eq!(labels("netflix", &f), [(1, "Add")]);
    for p in PROVIDERS {
        for c in services::cards(p, &f.ctx()) {
            let blocked = c.status == Status::Blocked;
            assert_eq!(blocked, c.route.blocked.is_some(), "{}", p.id);
            assert!(!blocked || (c.buttons.is_empty() && c.hint.is_none()));
        }
    }
    // A page without buttons can be left and nothing else.
    let mut s = page("disney-plus", &f);
    let keys = [Action::Ok, Action::Down, Action::Right, Action::OkLong];
    assert!(press(&mut s, &f, &keys).is_empty());
    assert_eq!(open(&s), Some(("disney-plus", ServiceView::Page, 0)));
    assert!(s.pointer(Target::Item(0), true, &f.ctx()).is_empty());
    press(&mut s, &f, &[Action::Back]);
    assert_eq!(open(&s), None);
}

#[test]
fn protected_video_is_asked_for_before_the_site_is_added() {
    let f = fixture();
    let mut s = page("netflix", &f);
    assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
    assert_eq!(open(&s), Some(("netflix", ServiceView::Consent, 0)));
    // Cancel is what OK would do.
    assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
    assert_eq!(open(&s), Some(("netflix", ServiceView::Page, 0)));
    assert!(press(&mut s, &f, &[Action::Ok, Action::Right, Action::Back]).is_empty());
    assert_eq!(open(&s), Some(("netflix", ServiceView::Page, 0)));
    let added = press(&mut s, &f, &[Action::Ok, Action::Right, Action::Ok]);
    assert_eq!(
        added,
        [Effect::Service(ServiceEffect::AddWebsite(Added {
            id: "netflix".into(),
            widevine: true,
        }))]
    );
    assert_eq!(open(&s), Some(("netflix", ServiceView::Page, 0)));
}

#[test]
fn a_site_without_protected_video_is_added_without_a_question() {
    let f = fixture();
    assert_eq!(labels("twitch", &f), [(0, "Google Play"), (1, "Add")]);
    let mut s = page("twitch", &f);
    assert_eq!(
        press(&mut s, &f, &[Action::Down, Action::Ok]),
        [Effect::Service(ServiceEffect::AddWebsite(Added {
            id: "twitch".into(),
            widevine: false,
        }))]
    );
}

#[test]
fn an_added_site_opens_and_can_be_removed() {
    let mut f = fixture();
    let app = add_website(&mut f, "netflix", false);
    assert_eq!(labels("netflix", &f), [(1, "Open"), (1, "Remove")]);
    let mut s = page("netflix", &f);
    assert_eq!(press(&mut s, &f, &[Action::Ok]), [Effect::Launch(app)]);
    assert_eq!(open(&s), None);
    f.apps[app].running = true;
    let mut s = page("netflix", &f);
    assert_eq!(press(&mut s, &f, &[Action::Ok]), [Effect::Resume(app)]);

    let mut s = page("netflix", &f);
    assert!(press(&mut s, &f, &[Action::Right, Action::Ok]).is_empty());
    assert_eq!(open(&s), Some(("netflix", ServiceView::Remove, 0)));
    assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
    assert_eq!(open(&s), Some(("netflix", ServiceView::Page, 1)));
    assert_eq!(
        press(&mut s, &f, &[Action::Ok, Action::Down, Action::Ok]),
        [Effect::Service(ServiceEffect::RemoveWebsite("netflix"))]
    );
    assert_eq!(open(&s), Some(("netflix", ServiceView::Page, 1)));
}

#[test]
fn uninstalling_a_site_from_its_options_asks_the_same() {
    let mut f = fixture();
    let app = add_website(&mut f, "netflix", false);
    let mut s = Shell::new();
    s.open_app_options(app, &f.ctx(), false);
    let at = app_options(&f.ctx(), app, false)
        .iter()
        .position(|o| *o == AppOption::Uninstall)
        .unwrap();
    let mut keys = vec![Action::Down; at];
    keys.push(Action::Ok);
    assert!(press(&mut s, &f, &keys).is_empty());
    assert_eq!(open(&s), Some(("netflix", ServiceView::Remove, 0)));
    assert_eq!(
        press(&mut s, &f, &[Action::Right, Action::Ok]),
        [Effect::Service(ServiceEffect::RemoveWebsite("netflix"))]
    );
    assert!(s.overlays.is_empty());
}

#[test]
fn the_android_app_comes_from_google_play_and_nowhere_else() {
    let mut f = fixture();
    // Everything ready: Google Play's own page.
    let mut s = page("crunchyroll", &f);
    assert_eq!(
        press(&mut s, &f, &[Action::Ok]),
        [Effect::Service(ServiceEffect::GooglePlay(
            "com.crunchyroll.crunchyroid"
        ))]
    );
    assert!(hints("crunchyroll", &f)[0].unwrap().contains("Settings"));
    // It is installed.
    let app = add_android(&mut f, "com.crunchyroll.crunchyroid");
    assert_eq!(labels("crunchyroll", &f), [(0, "Open"), (1, "Add")]);
    assert_eq!(hints("crunchyroll", &f), [None, None]);
    let mut s = page("crunchyroll", &f);
    assert_eq!(press(&mut s, &f, &[Action::Ok]), [Effect::Launch(app)]);
    f.apps.pop();

    // Android was set up with Aurora Store: that is no official source.
    f.sys.android_image = Some("atv16-vanilla".into());
    assert_eq!(labels("crunchyroll", &f), [(1, "Add")]);
    assert_eq!(
        hints("crunchyroll", &f)[0],
        Some("Android was set up without Google Play")
    );
    // Not set up yet: Settings → Android.
    f.sys.android_image = None;
    let mut s = page("crunchyroll", &f);
    assert_eq!(
        labels("crunchyroll", &f),
        [(0, "Set up Android"), (1, "Add")]
    );
    assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
    assert_eq!(
        (s.page, s.current_category()),
        (Page::Settings, Category::Android)
    );
    assert!(s.settings_rows_focus && s.overlays.is_empty());
    assert_eq!(
        s.settings_rows(&f.ctx())[s.settings_row].id,
        RowId::AndroidSetup
    );
    // No Android on this TV at all.
    f.sys.android = Default::default();
    assert_eq!(labels("crunchyroll", &f), [(1, "Add")]);
    assert_eq!(
        hints("crunchyroll", &f)[0],
        Some("Android apps aren't available on this TV")
    );
}

#[test]
fn cattube_stays_the_way_to_youtube() {
    let mut f = fixture();
    assert_eq!(labels("youtube", &f), [(0, "Details"), (1, "Google Play")]);
    let mut s = page("youtube", &f);
    assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
    assert!(matches!(s.overlay(), Some(Overlay::StoreApp { item, .. }) if item.name == "CatTube"));
    f.apps.push(AppView {
        entry: CatosApp::CatTube.local_entry("cattube".into()),
        installed: true,
        running: false,
    });
    assert_eq!(labels("youtube", &f), [(0, "Open"), (1, "Google Play")]);
    let mut s = page("youtube", &f);
    assert_eq!(
        press(&mut s, &f, &[Action::Ok]),
        [Effect::OpenCatosApp(CatosApp::CatTube)]
    );
    assert_eq!(open(&s), None);
}

#[test]
fn keys_and_pointer_reach_every_button() {
    let mut f = fixture();
    add_website(&mut f, "twitch", false);
    add_android(&mut f, "tv.twitch.android.app");
    assert_eq!(
        labels("twitch", &f),
        [(0, "Open"), (1, "Open"), (1, "Remove")]
    );
    let mut s = page("twitch", &f);
    for (key, at) in [
        (Action::Up, 0),
        (Action::Left, 0),
        (Action::Right, 0),
        (Action::Down, 1),
        (Action::Left, 1),
        (Action::Right, 2),
        (Action::Right, 2),
        (Action::Down, 2),
        // One button above two: it is the one above both.
        (Action::Up, 0),
    ] {
        press(&mut s, &f, &[key]);
        assert_eq!(open(&s), Some(("twitch", ServiceView::Page, at)), "{key:?}");
    }
    s.pointer(Target::Item(2), false, &f.ctx());
    assert_eq!(open(&s), Some(("twitch", ServiceView::Page, 2)));
    s.pointer(Target::Item(2), true, &f.ctx());
    assert_eq!(open(&s), Some(("twitch", ServiceView::Remove, 0)));
    let removed = s.pointer(Target::Item(1), true, &f.ctx());
    assert_eq!(
        removed,
        [Effect::Service(ServiceEffect::RemoveWebsite("twitch"))]
    );
    // Beside the page: back.
    s.pointer(Target::Outside, true, &f.ctx());
    assert_eq!(open(&s), None);
}

#[test]
fn a_hidden_app_doesnt_show_here_either() {
    let mut f = fixture();
    let app = add_website(&mut f, "netflix", false);
    let view = f.apps.remove(app);
    f.prefs.hidden_apps.push(view.entry.id.clone());
    f.sys.hidden_apps.push(view);
    let cards = services::cards(service("netflix"), &f.ctx());
    assert_eq!(cards.len(), 1, "only the Android app is left");
    assert_eq!(
        services::status(service("netflix"), &f.ctx()),
        Status::Blocked
    );
    // CatTube and YouTube's Android app hidden: no YouTube.
    f.prefs.hidden_apps.push(CatosApp::CatTube.id().into());
    let app = add_android(&mut f, "com.google.android.youtube.tv");
    let view = f.apps.remove(app);
    f.sys.hidden_apps.push(view);
    let ids: Vec<_> = services::listed(&f.ctx()).iter().map(|p| p.id).collect();
    assert!(
        !ids.contains(&"youtube") && ids.contains(&"netflix"),
        "{ids:?}"
    );
}

#[test]
fn a_missing_browser_is_said_and_the_site_can_still_go() {
    let mut f = fixture();
    // The shell drops apps whose program is missing.
    add_website(&mut f, "netflix", false);
    f.apps.pop();
    assert_eq!(labels("netflix", &f), [(1, "Remove")]);
    assert_eq!(
        hints("netflix", &f)[1],
        Some("Firefox isn't installed on this TV")
    );
}

#[test]
fn the_page_shows_what_tests_say() {
    let mut f = fixture();
    let netflix = service("netflix");
    assert_eq!(services::status(netflix, &f.ctx()), Status::Untested);
    let text = "service = netflix\nway = website\ndate = 2027-01-03\nopens = pass\n";
    f.sys.service_tests = vec![Test::parse(text).unwrap()];
    assert_eq!(services::status(netflix, &f.ctx()), Status::Partly);
    let ctx = f.ctx();
    let cards = services::cards(netflix, &ctx);
    assert_eq!(cards[1].test.unwrap().field("date"), "2027-01-03");
    assert!(cards[0].test.is_none());
    assert_eq!(cards[1].explanation(), cards[1].route.note);

    // Videos don't play: that is what the card says then.
    let text = format!("{text}plays = fail\nerror = M7701-1003\n");
    f.sys.service_tests = vec![Test::parse(&text).unwrap()];
    let ctx = f.ctx();
    let cards = services::cards(netflix, &ctx);
    assert_eq!(cards[1].status, Status::Blocked);
    assert_eq!(
        cards[1].explanation(),
        "Videos didn't play in the last test."
    );
    // What the service itself rules out stays the reason.
    assert_eq!(cards[0].explanation(), cards[0].route.blocked.unwrap());
}

#[test]
fn search_finds_services_that_arent_there_yet() {
    let mut f = fixture();
    let mut s = Shell::new();
    let mut hits = |q: &str, f: &Fixture| -> Vec<String> {
        s.search_osk.set_text(q);
        s.search_results(&f.ctx())
            .into_iter()
            .filter_map(|h| match h {
                SearchHit::Store(i) => Some(i.name),
                _ => None,
            })
            .collect()
    };
    assert_eq!(hits("disney", &f), ["Disney+"]);
    assert_eq!(hits("NETF", &f), ["Netflix"]);
    add_website(&mut f, "netflix", false);
    assert!(hits("netflix", &f).is_empty(), "it is among the apps now");

    let mut s = Shell::new();
    s.open_page(Page::Search);
    s.search_osk.set_text("disney");
    s.search_focus = SearchFocus::Results;
    s.search_index = 0;
    assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
    assert_eq!(open(&s), Some(("disney-plus", ServiceView::Page, 0)));
}
