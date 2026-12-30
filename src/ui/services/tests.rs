//! Every service's page, on TVs that have more or less of what it needs,
//! drawn in every language.
//!
//! `CATOSTV_PICTURES=/tmp/s cargo test -p catostv --lib ui::services` leaves
//! a picture of each.

use super::*;
use crate::i18n::trial;
use crate::images::Images;
use crate::ui::preview::Stage;
use crate::ui::shell as screen;
use catostv_core::apps::{AppEntry, AppSource};
use catostv_core::display::DisplayPrefs;
use catostv_core::fin;
use catostv_core::input::Action::{self, *};
use catostv_core::prefs::UiPrefs;
use catostv_core::providers::record::Test;
use catostv_core::providers::website::{self, Added};
use catostv_core::providers::{PROVIDERS, Source, Way, by_id};
use catostv_core::settings::{AppView, ShellContext, SystemSnapshot};
use catostv_core::shell::{AppOption, Page, STORE_CATS, STORE_COLS, SearchFocus, Shell, StoreCat};
use catostv_core::usage::Usage;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

struct World {
    shell: Shell,
    apps: Vec<AppView>,
    sys: SystemSnapshot,
    prefs: UiPrefs,
    display: DisplayPrefs,
    media: fin::Media,
}

impl World {
    /// Android with Google Play, and nothing of a service yet.
    fn new() -> Self {
        let mut sys = SystemSnapshot {
            appliance: true,
            flatpak_available: true,
            wifi_on: Some(true),
            android_image: Some("atv16-gapps".into()),
            ..SystemSnapshot::default()
        };
        sys.android.installed = true;
        sys.android.initialized = true;
        Self {
            shell: Shell::new(),
            apps: vec![],
            sys,
            prefs: UiPrefs::default(),
            display: DisplayPrefs::default(),
            media: fin::Media::default(),
        }
    }

    fn ctx(&self) -> ShellContext<'_> {
        ShellContext {
            media: &self.media,
            apps: &self.apps,
            sys: &self.sys,
            prefs: &self.prefs,
            display: &self.display,
        }
    }

    fn go(mut self, actions: &[Action]) -> Self {
        let mut shell = std::mem::take(&mut self.shell);
        for a in actions {
            shell.handle(*a, &self.ctx());
        }
        shell.clamp(&self.ctx());
        self.shell = shell;
        self
    }

    /// Store → Streaming services, on the `n`th tile.
    fn store(mut self, n: usize) -> Self {
        self.shell.page = Page::Store;
        let cat = STORE_CATS.iter().position(|c| *c == StoreCat::Services);
        self.shell.store_cat = cat.unwrap();
        let (down, right) = (n / STORE_COLS, n % STORE_COLS);
        self.go(&[Right])
            .go(&vec![Down; down])
            .go(&vec![Right; right])
    }

    fn page(self, id: &str) -> Self {
        let at = PROVIDERS.iter().position(|p| p.id == id).unwrap();
        let w = self.store(at).go(&[Ok]);
        match w.shell.overlay() {
            Some(Overlay::Service { service, .. }) => assert_eq!(service.id, id),
            o => panic!("not the page of {id}: {o:?}"),
        }
        w
    }

    fn site(mut self, id: &str) -> Self {
        self.prefs.add_website(Added {
            id: id.into(),
            widevine: true,
        });
        let entry = website::entry(by_id(id).unwrap(), Path::new("/home/tv"));
        self.app(entry.unwrap())
    }

    fn android(self, name: &str, package: &str) -> Self {
        self.app(AppEntry {
            id: format!("android-{package}"),
            name: name.into(),
            subtitle: String::new(),
            icon: "android".into(),
            accent: "green".into(),
            command: String::new(),
            singleton: true,
            icon_path: None,
            source: AppSource::Android {
                package: package.into(),
            },
        })
    }

    fn app(mut self, entry: AppEntry) -> Self {
        self.apps.push(AppView {
            entry,
            installed: true,
            running: false,
        });
        self
    }

    fn view<R>(&self, now: f64, f: impl FnOnce(&ShellView) -> R) -> R {
        let (none, thumbs, cache) = (HashMap::new(), HashMap::new(), HashMap::new());
        f(&ShellView {
            shell: &self.shell,
            ctx: &self.ctx(),
            images: &Images::new(),
            store_icons: &none,
            toast: None,
            confirm_left: None,
            now,
            launching: None,
            launch_splash: None,
            launch_cold: false,
            since_start: 100.0,
            page_t: 1.0,
            shots: &none,
            thumbs: &thumbs,
            usage: &Usage::default(),
            fin_cache: &cache,
            fin_wanted: &RefCell::default(),
            over_app: false,
            blank: false,
            volume_t: 0.0,
            saver: None,
            home_bg: None,
        })
    }
}

/// A service with all three kinds of ways and long texts, which no real one
/// has so far.
fn with_everything() -> &'static Provider {
    let web = by_id("disney-plus").unwrap().website().unwrap();
    let route = |way, blocked: bool| Route {
        way,
        blocked: blocked.then_some(web.blocked.unwrap()),
        note: "CatosTV's Android has software copy protection only (Widevine L3). Disney+ refuses to play, keeps loading or drops to low quality.",
        device: "One of the Android TV models Disney+ lists, with Android 6 or later",
        protection: "",
        sources: const {
            &[Source {
                url: "ANDROID.md",
                says: "",
            }]
        },
    };
    let routes = vec![
        route(Way::Catos(catostv_core::catos_apps::App::CatTube), false),
        route(
            Way::AndroidTv {
                package: "com.example.tv",
            },
            false,
        ),
        route(web.way, true),
    ];
    Box::leak(Box::new(Provider {
        routes: Vec::leak(routes),
        ..*by_id("hulu").unwrap()
    }))
}

/// Everything there is to see.
fn scenes(mut show: impl FnMut(&str, World)) {
    // The Store.
    show("store-first", World::new().store(0));
    let some = World::new().site("netflix");
    show(
        "store-some",
        some.android("Twitch", "tv.twitch.android.app").store(1),
    );
    show("store-blocked", World::new().store(4));
    let mut w = World::new();
    w.shell.page = Page::Search;
    w.shell.search_osk.set_text("prime");
    w.shell.search_focus = SearchFocus::Results;
    show("search", w);

    // Every page where all is ready.
    for p in PROVIDERS {
        show(&format!("page-{}", p.id), World::new().page(p.id));
    }
    // Less, or more, of what it takes.
    show(
        "netflix-added",
        World::new().site("netflix").page("netflix"),
    );
    let mut w = World::new().site("netflix");
    w.apps.clear();
    show("netflix-no-firefox", w.page("netflix"));
    let mut w = World::new();
    w.sys.android_image = None;
    show("crunchyroll-no-android-yet", w.page("crunchyroll"));
    let mut w = World::new();
    w.sys.android_image = Some("atv16-vanilla".into());
    show("crunchyroll-no-play", w.page("crunchyroll"));
    let mut w = World::new();
    w.sys.android = Default::default();
    show("crunchyroll-no-android", w.page("crunchyroll"));
    let twitch = World::new().android("Twitch", "tv.twitch.android.app");
    show(
        "twitch-both",
        twitch.site("twitch").page("twitch").go(&[Down, Right]),
    );
    // Tested.
    let mut w = World::new().site("netflix");
    let record = "service = netflix\nway = website\ndate = 2027-01-03\nruntime = Firefox 162.0.2\nresolution = 1920x1080\ncpu = Intel N150\nopens = pass\n";
    w.sys.service_tests = vec![Test::parse(record).unwrap()];
    show("netflix-tested", w.page("netflix"));
    let mut w = World::new().site("netflix");
    let failed = format!("{record}plays = fail\nerror = M7701-1003\n");
    w.sys.service_tests = vec![Test::parse(&failed).unwrap()];
    show("netflix-didnt-play", w.page("netflix"));
    // All kinds of ways at once.
    let mut w = World::new().store(0);
    w.shell.overlays.push(Overlay::Service {
        service: with_everything(),
        view: ServiceView::Page,
        index: 1,
    });
    show("three-ways", w);

    // The questions, over the page…
    show("ask-allow", World::new().page("netflix").go(&[Ok]));
    let added = World::new().site("prime-video").page("prime-video");
    show("ask-remove", added.go(&[Right, Ok, Right]));
    // … and on their own.
    let mut w = World::new().site("netflix");
    w.shell.overlays.push(Overlay::AppOptions {
        app: 0,
        movable: false,
        index: 0,
    });
    let options = catostv_core::shell::app_options(false, true, false);
    let at = options.iter().position(|o| *o == AppOption::Uninstall);
    show("ask-alone", w.go(&vec![Down; at.unwrap()]).go(&[Ok]));
}

/// Texts that only show up in states without a scene of their own.
fn other_texts() {
    let services = PROVIDERS.iter().flat_map(|p| {
        let ways = p.routes.iter().flat_map(|r| {
            let (way, runtime) = (r.way.label(), r.way.runtime());
            [r.explanation(None), r.device, way, runtime]
        });
        [p.blurb, p.account, p.region].into_iter().chain(ways)
    });
    let labels = Status::ALL.map(Status::label);
    let rest = ["No streaming services", "%1 is on Home now"];
    for text in services.chain(labels).chain(rest) {
        if !text.is_empty() {
            crate::i18n::tr(text);
        }
    }
}

/// Draw every `of`th scene in `locale`, from `part` on. What is wrong with
/// the layout comes back, and the texts without a translation.
fn draw_part(locale: &'static str, part: usize, of: usize) -> (Vec<String>, BTreeSet<String>) {
    let mut wrong = Vec::new();
    let missing = trial::speak(locale, || {
        let mut stage = Stage::new();
        let mut n = 0;
        scenes(|name, w| {
            n += 1;
            if n % of != part {
                return;
            }
            // The whole screen, as on the TV.
            let hits = stage.play(0.6, |c, now| w.view(now, |v| screen::draw(c, v)));
            stage.picture(&format!("{locale}-{name}"));
            let Some(Overlay::Service {
                service,
                view,
                index,
            }) = w.shell.overlay()
            else {
                let seen = |t: &Target| hits.iter().any(|(_, h)| h == t);
                let there = match w.shell.page {
                    Page::Search => seen(&Target::SearchHit(0)),
                    _ => (0..PROVIDERS.len()).all(|i| seen(&Target::StoreItem(i))),
                };
                if !there {
                    wrong.push(format!("{locale}, {name}: something is out of sight"));
                }
                return;
            };
            // The page or question alone, so that nothing shines through.
            let mut alone = w.shell.clone();
            alone.overlays.clear();
            let buttons = services::buttons(service, &w.ctx()).len();
            let buttons = if *view == ServiceView::Page {
                buttons
            } else {
                2
            };
            let alone = World {
                shell: alone,
                ..World::new()
            };
            let alone = World {
                apps: w.apps.clone(),
                sys: w.sys.clone(),
                prefs: w.prefs.clone(),
                ..alone
            };
            let hits = stage.play(0.3, |c, now| {
                alone.view(now, |v| super::draw(c, v, service, *view, *index));
            });
            let mut faults = stage.faults(&hits, buttons);
            if *view == ServiceView::Page {
                faults.extend(outside_their_card(&stage, service, &w.ctx()));
            }
            wrong.extend(faults.into_iter().map(|f| format!("{locale}, {name}: {f}")));
        });
    });
    (wrong, missing)
}

/// Texts under the header that no card holds. (The line below the cards of a
/// service that is blocked altogether has its place there.)
fn outside_their_card(
    stage: &Stage,
    service: &'static Provider,
    ctx: &ShellContext,
) -> Vec<String> {
    let cards = services::cards(service, ctx);
    let blocked = cards.iter().all(|c| c.status == Status::Blocked);
    let places: Vec<_> = places(cards.len(), blocked).collect();
    assert_eq!(places.len(), cards.len());
    let below = places.last().map_or(0.0, |(y, h)| y + h);
    let texts = stage.texts().iter().filter(|t| t.rect.min.y > TOP - 20.0);
    texts
        .filter(|t| {
            let (top, bottom) = (t.rect.min.y, t.rect.max.y);
            let held = places
                .iter()
                .any(|(y, h)| top > y + 6.0 && bottom < y + h - 6.0);
            !(held || blocked && top > below)
        })
        .map(|t| format!("\"{}\" leaves its card", t.text))
        .collect()
}

#[test]
fn every_page_fits_and_speaks_every_language() {
    let mut wrong = Vec::new();
    let mut missing = BTreeSet::new();
    std::thread::scope(|s| {
        let parts = [("en", 0), ("en", 1), ("zh-CN", 0), ("zh-CN", 1)];
        for part in parts.map(|(locale, k)| s.spawn(move || draw_part(locale, k, 2))) {
            let (layout, texts) = part.join().unwrap();
            wrong.extend(layout);
            missing.extend(texts);
        }
    });
    missing.extend(trial::speak("zh-CN", other_texts));
    // Names stay as they are.
    const NAMES: [&str; 3] = ["CatosTV", "Firefox", "Google Play"];
    missing.retain(|t| !NAMES.contains(&t.as_str()));
    wrong.extend(missing.iter().map(|t| format!("no translation: {t:?}")));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What is blocked says so, with the reason, where the button would be.
#[test]
fn a_blocked_way_is_told_apart_and_explained() {
    let mut stage = Stage::new();
    let (w, disney) = (World::new(), by_id("disney-plus").unwrap());
    let hits = stage.play(0.6, |c, now| {
        w.view(now, |v| super::draw(c, v, disney, ServiceView::Page, 0));
    });
    let buttons = hits
        .iter()
        .filter(|(_, t)| matches!(t, Target::Item(k) if *k != usize::MAX));
    assert_eq!(buttons.count(), 0);
    let read = |text: &str| stage.texts().iter().filter(|t| t.text == text).count();
    assert_eq!(read(Status::Blocked.label()), 2);
    for route in disney.routes {
        assert_eq!(read(route.blocked.unwrap()), 1);
    }
    assert_eq!(read(Status::Verified.label()), 0);
}
