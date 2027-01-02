//! Recents, the dialogs about what runs, and what an app may use, drawn in
//! every language.
//!
//! `CATOSTV_PICTURES=/tmp/open cargo test -p catostv --lib ui::running` leaves
//! a picture of each.

use crate::i18n::trial;
use crate::ui::preview::{Stage, view};
use crate::ui::shell as screen;
use catostv_core::apps::{AppEntry, AppSource};
use catostv_core::desk::{Card, Place};
use catostv_core::display::DisplayPrefs;
use catostv_core::fin;
use catostv_core::input::Action::{self, *};
use catostv_core::permissions::Permissions;
use catostv_core::prefs::UiPrefs;
use catostv_core::programs::Part;
use catostv_core::running::{Running, programs};
use catostv_core::settings::{AppView, ShellContext, SystemSnapshot};
use catostv_core::shell::{Overlay, Page, Shell, Target};
use catostv_core::usage::{AppUsage, Usage};
use std::collections::BTreeSet;

struct World {
    shell: Shell,
    apps: Vec<AppView>,
    sys: SystemSnapshot,
    prefs: UiPrefs,
    display: DisplayPrefs,
    media: fin::Media,
    running: Running,
}

/// The one game of this world.
const GAME: &str = "Minecraft* 1.21.4 - Singleplayer";
const MODRINTH: usize = 0;
const FIREFOX: usize = 1;
const PLEX: usize = 2;

impl World {
    /// A game out of its launcher, two windows of a browser, and an Android
    /// app.
    fn new() -> Self {
        let app = |id: &str, name: &str, icon: &str, accent: &str, source| AppView {
            entry: AppEntry {
                id: id.into(),
                name: name.into(),
                subtitle: String::new(),
                icon: icon.into(),
                accent: accent.into(),
                command: id.into(),
                singleton: true,
                icon_path: None,
                source,
            },
            installed: true,
            running: true,
        };
        let plex = AppSource::Android {
            package: "com.plexapp.android".into(),
        };
        let configured = || AppSource::Configured;
        let apps = vec![
            app("modrinth", "Modrinth App", "game", "green", configured()),
            app("firefox", "Firefox", "browser", "orange", configured()),
            app("plex", "Plex", "android", "sky", plex),
        ];
        let window = |id: u64, name: &str, entry| Card {
            place: Place::Window(id),
            entry,
            name: name.into(),
            title: None,
            app: format!("window:{}", name.to_lowercase()),
            class: name.into(),
            pid: None,
            from: None,
            with: vec![],
        };
        let page = |id, title: &str| Card {
            title: Some(title.into()),
            app: "firefox".into(),
            ..window(id, "Firefox", Some(FIREFOX))
        };
        let cards = vec![
            Card {
                pid: Some(4711),
                from: Some(MODRINTH),
                ..window(2, GAME, None)
            },
            Card {
                with: vec![GAME.into()],
                app: "modrinth".into(),
                ..window(1, "Modrinth App", Some(MODRINTH))
            },
            page(
                3,
                "Weather forecast for the whole of next week - Mozilla Firefox",
            ),
            page(4, "News"),
            // A game whose process nobody knows.
            Card {
                from: Some(MODRINTH),
                ..window(5, "Shader browser", None)
            },
            Card {
                place: Place::App("plex".into()),
                app: "plex".into(),
                ..window(0, "Plex", Some(PLEX))
            },
        ];
        let uses = |cpu, mb: u64| AppUsage {
            cpu,
            memory: mb << 20,
            graphics: None,
        };
        let usage = Usage {
            parts: [
                (Part::Own(4711), uses(41.0, 3300)),
                (Part::App("modrinth".into()), uses(0.4, 410)),
                (Part::App("firefox".into()), uses(6.0, 1240)),
                (
                    Part::Unit("app-flatpak-org.videolan.VLC-9.scope".into()),
                    uses(0.0, 96),
                ),
                (Part::App("secret".into()), uses(2.0, 210)),
                (Part::Android, uses(3.0, 1900)),
            ]
            .into(),
            cpu: 55.0,
            mem_used: 6 << 30,
            mem_total: 16 << 30,
            ..Usage::default()
        };
        let mut secret = apps[MODRINTH].clone();
        secret.entry.id = "secret".into();
        let sys = SystemSnapshot {
            hidden_apps: vec![secret],
            ..SystemSnapshot::default()
        };
        Self {
            shell: Shell::speaking(crate::i18n::tr),
            apps,
            sys,
            prefs: UiPrefs::default(),
            display: DisplayPrefs::default(),
            media: fin::Media::default(),
            running: Running { cards, usage },
        }
    }

    /// Nothing is open.
    fn idle(mut self) -> Self {
        self.running.cards.clear();
        self
    }

    /// The page with everything that runs.
    fn programs(self, actions: &[Action]) -> Self {
        self.recents(&[Down, Right, Ok]).go(actions)
    }

    /// … and what can be done with this one.
    fn program(self, name: &str) -> Self {
        let all = programs(&self.ctx());
        let at = all.iter().position(|p| p.name == name);
        let at = at.unwrap_or_else(|| panic!("no {name}"));
        self.programs(&vec![Down; at]).go(&[Ok])
    }

    fn ctx(&self) -> ShellContext<'_> {
        ShellContext {
            media: &self.media,
            running: &self.running,
            apps: &self.apps,
            sys: &self.sys,
            prefs: &self.prefs,
            display: &self.display,
        }
    }

    fn recents(mut self, actions: &[Action]) -> Self {
        self.shell.page = Page::Recents;
        self.go(actions)
    }

    fn go(mut self, actions: &[Action]) -> Self {
        let mut shell = std::mem::take(&mut self.shell);
        shell.clamp(&self.ctx());
        for a in actions {
            shell.handle(*a, &self.ctx());
        }
        shell.clamp(&self.ctx());
        self.shell = shell;
        self
    }
}

/// Everything there is to see.
fn scenes(mut show: impl FnMut(&str, World)) {
    show("recents", World::new().recents(&[]));
    show("recents-launcher", World::new().recents(&[Right, Up]));
    show(
        "recents-second",
        World::new().recents(&[Right, Right, Right]),
    );
    show("recents-all", World::new().recents(&[Down]));
    show("recents-none", World::new().idle().recents(&[]));
    let mut one = World::new().recents(&[Right, Up, Ok]);
    show("close-with", one);
    one = World::new();
    one.running.cards[1].with = ["Minecraft* 1.21.4", "World editor", "Shader browser"]
        .map(Into::into)
        .into();
    show("close-with-many", one.recents(&[Right, Up, Ok, Right]));
    show("programs", World::new().programs(&[]));
    show("programs-last", World::new().programs(&[Down; 12]));
    for (name, program) in [
        ("program-game", GAME),
        ("program-launcher", "Modrinth App"),
        ("program-unknown", "Shader browser"),
        ("program-android-app", "Plex"),
        ("program-background", "org.videolan.VLC"),
        ("program-android", "Android"),
    ] {
        show(name, World::new().program(program));
    }
    one = World::new().recents(&[]);
    let mut shell = std::mem::take(&mut one.shell);
    shell.still_open(1, &one.ctx());
    one.shell = shell;
    show("program-still-open", one);
    one = World::new();
    one.sys.hidden_apps[0].running = true;
    one.shell.overlays.push(Overlay::HiddenApps { index: 0 });
    show("hidden-apps", one.go(&[]));
    one = World::new();
    one.sys.hidden_apps[0].running = true;
    one.shell.overlays.push(Overlay::HiddenApps { index: 0 });
    show("hidden-app-options", one.go(&[Options, Down]));
    let asked = "[Context]\nshared=network;\nsockets=pulseaudio;\ndevices=all;\n\
                 filesystems=xdg-download;\n";
    let known = |changed| {
        let mut now = Permissions::parse(asked);
        now.changed = changed;
        Some(Result::Ok(now))
    };
    for (name, permissions, index) in [
        ("permissions", known(false), 0),
        ("permissions-changed", known(true), 6),
        ("permissions-asked", None, 0),
        ("permissions-none", Some(Err("It isn't there".into())), 0),
    ] {
        let mut w = World::new();
        w.shell.permissions = permissions;
        w.shell.overlays.push(Overlay::Permissions {
            app_id: "org.mozilla.firefox".into(),
            name: "Firefox".into(),
            index,
        });
        show(name, w);
    }
}

fn draw(locale: &'static str) -> (Vec<String>, BTreeSet<String>) {
    let mut wrong = Vec::new();
    let missing = trial::speak(locale, || {
        let mut stage = Stage::new();
        scenes(|name, w| {
            let mut play = |w: &World| {
                stage.play(0.6, |c, now| {
                    view(&w.shell, &w.ctx(), now, |v| screen::draw(c, v));
                })
            };
            let hits = play(&w);
            stage.picture(&format!("{locale}-{name}"));
            let Some(dialog) = w.shell.overlay() else {
                let open = !w.running.cards.is_empty();
                for (t, want) in [
                    (Target::RecentCard(w.shell.recents.card), open),
                    (Target::RecentCloseAll, open),
                    (Target::RecentPrograms, true),
                ] {
                    if hits.iter().any(|(_, h)| *h == t) != want {
                        wrong.push(format!("{locale}, {name}: {t:?}"));
                    }
                }
                return;
            };
            // The dialog alone, so that nothing shines through.
            let hits = stage.play(0.3, |c, now| {
                view(&w.shell, &w.ctx(), now, |v| {
                    screen::draw_overlay(c, v, dialog);
                });
            });
            // (A list that is scrolled down has left its first rows behind.)
            let buttons = match name {
                "programs-last" | "permissions-asked" | "permissions-none" => 0,
                _ => 2,
            };
            let faults = stage.faults(&hits, buttons);
            wrong.extend(faults.into_iter().map(|f| format!("{locale}, {name}: {f}")));
        });
    });
    (wrong, missing)
}

#[test]
fn every_dialog_fits_and_speaks_every_language() {
    let mut wrong = Vec::new();
    for locale in ["en", "zh-CN"] {
        let (layout, missing) = draw(locale);
        wrong.extend(layout);
        wrong.extend(missing.iter().map(|t| format!("no translation: {t:?}")));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_card_says_which_window_it_is_and_what_it_uses() {
    let mut stage = Stage::new();
    let mut read = |w: &World| {
        stage.play(0.6, |c, now| {
            view(&w.shell, &w.ctx(), now, |v| screen::draw(c, v));
        });
        let texts = stage.texts().iter().map(|t| t.text.clone());
        texts.collect::<Vec<_>>()
    };
    let texts = read(&World::new().recents(&[]));
    let has = |text: &str| texts.iter().any(|t| t == text);
    assert!(has("Minecraft* 1.21.4 - Singleplayer"), "{texts:?}");
    assert!(has("CPU 41%   ·   3.2 GB"), "{texts:?}");
    assert!(has("Modrinth App"), "{texts:?}");
    let texts = read(&World::new().recents(&[Right, Right]));
    let long = |t: &String| t.starts_with("Firefox · Weather") && t.ends_with('…');
    assert!(texts.iter().any(long), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Firefox · News"), "{texts:?}");
}
