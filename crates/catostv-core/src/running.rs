//! What is open, what runs besides, and what it uses, for Recents and the page
//! "Running programs".

use crate::android;
use crate::apps::AppSource;
use crate::desk::{Card, Place};
use crate::hidden_apps::hides_player;
use crate::playback::Source;
use crate::programs::{Known, Part, app_in_unit};
use crate::settings::{AppView, ShellContext, SystemSnapshot};
use crate::usage::{AppUsage, Usage};

#[derive(Debug, Clone, Default)]
pub struct Running {
    /// What Recents shows ([`crate::desk::cards`]).
    pub cards: Vec<Card>,
    /// What it used a moment ago.
    pub usage: Usage,
}

/// Nothing is open, and nobody knows what is used.
pub static NOTHING: Running = Running {
    cards: Vec::new(),
    usage: Usage {
        parts: std::collections::BTreeMap::new(),
        cpu: 0.0,
        graphics: None,
        mem_used: 0,
        mem_total: 0,
        waits: None,
    },
};

impl Running {
    /// What this card's program is measured and ended by.
    pub fn part_of(&self, card: &Card, home: &[AppView]) -> Option<&Part> {
        let part = |part: Part| Some(self.usage.parts.get_key_value(&part)?.0);
        if let Some(own) = card.pid.and_then(|pid| part(Part::Own(pid))) {
            return Some(own);
        }
        let app = card.entry.map(|i| &home[i]);
        let names = [
            Some(&card.app),
            app.map(|a| &a.entry.id),
            Some(&card.class),
            app.and_then(flatpak),
        ];
        let names = || names.into_iter().flatten().filter(|n| !n.is_empty());
        names()
            .find_map(|name| part(Part::App(name.clone())))
            // The browser for a link in some app, say.
            .or_else(|| {
                let is = |p: &&Part| match p {
                    Part::Unit(unit) => names().any(|n| *n == app_in_unit(unit)),
                    _ => false,
                };
                self.usage.parts.keys().find(is)
            })
    }

    pub fn uses(&self, card: &Card, home: &[AppView]) -> Option<AppUsage> {
        self.usage.parts.get(self.part_of(card, home)?).copied()
    }
}

fn flatpak(app: &AppView) -> Option<&String> {
    match &app.entry.source {
        AppSource::Flatpak { app_id } => Some(app_id),
        _ => None,
    }
}

/// Something that runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    /// Stays the same as long as it runs.
    pub key: String,
    pub kind: Kind,
    /// Its place on Home.
    pub entry: Option<usize>,
    pub name: String,
    /// What it is ended by. Empty: nobody knows its processes.
    pub parts: Vec<Part>,
    /// `None` as well where an earlier window of it says it already.
    pub uses: Option<AppUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// It has a card in Recents.
    Open(Card),
    /// It has no window, and is not on Home or has lost its window.
    Background,
    /// Android, with its apps that are not open.
    Android,
    /// The hidden apps that run. Which ones, nobody says.
    Hidden,
    /// CatosTV and the system.
    System,
}

/// Everything that runs: what Recents shows, and then the rest.
pub fn programs(ctx: &ShellContext) -> Vec<Program> {
    list(ctx.running, ctx.apps, ctx.sys)
}

/// The same outside of the interface.
pub fn list(running: &Running, home: &[AppView], sys: &SystemSnapshot) -> Vec<Program> {
    let usage = &running.usage;
    let mut all: Vec<Program> = Vec::new();
    for card in &running.cards {
        let part = running.part_of(card, home);
        let said = part.is_some_and(|p| all.iter().any(|o| o.parts.contains(p)));
        all.push(Program {
            key: match &card.place {
                Place::Window(id) => format!("window {id}"),
                Place::App(app) => format!("app {app}"),
            },
            kind: Kind::Open(card.clone()),
            entry: card.entry,
            name: card.name.clone(),
            parts: part.cloned().into_iter().collect(),
            uses: part.filter(|_| !said).map(|p| usage.parts[p]),
        });
    }
    let mut rest: Vec<Program> = Vec::new();
    for (part, uses) in &usage.parts {
        if all.iter().any(|p| p.parts.contains(part)) {
            continue;
        }
        let Some((kind, entry, name)) = without_card(part, home, sys) else {
            continue;
        };
        if let Some(same) = rest.iter_mut().find(|p| p.kind == kind && p.name == name) {
            same.parts.push(part.clone());
            *same.uses.get_or_insert_default() += *uses;
            continue;
        }
        rest.push(Program {
            key: format!("{kind:?} {name}"),
            kind,
            entry,
            name,
            parts: vec![part.clone()],
            uses: Some(*uses),
        });
    }
    rest.sort_by_key(|p| (p.kind != Kind::Background, p.name.to_lowercase()));
    all.extend(rest);
    if usage.mem_total > 0 {
        all.push(Program {
            key: "system".into(),
            kind: Kind::System,
            entry: None,
            name: "CatosTV and the system".into(),
            parts: vec![],
            uses: Some(usage.system()),
        });
    }
    all
}

/// What this is that Recents doesn't show, its place on Home, and its name.
fn without_card(
    part: &Part,
    home: &[AppView],
    sys: &SystemSnapshot,
) -> Option<(Kind, Option<usize>, String)> {
    let is_android = (Kind::Android, None, "Android".to_string());
    let id = match part {
        Part::Android => return Some(is_android),
        Part::App(id) if id == android::SESSION_APP_ID => return Some(is_android),
        // Its window has just gone. The next time it is its launcher's.
        Part::Own(_) => return None,
        Part::App(id) => id.clone(),
        Part::Unit(unit) => app_in_unit(unit),
    };
    let is = |v: &&AppView| v.entry.id == id || flatpak(v) == Some(&id);
    let hidden = &sys.hidden_apps;
    let player = Source::from_window(&id);
    let plays = |source| hides_player(hidden.iter().map(|v| &v.entry), source);
    if hidden.iter().any(|v| is(&v)) || player.is_some_and(plays) {
        return Some((Kind::Hidden, None, "Hidden apps".into()));
    }
    let entry = home.iter().position(|app| is(&app));
    let name = match entry.map(|i| &home[i]) {
        // Android keeps some ready that are not open.
        Some(app) if matches!(app.entry.source, AppSource::Android { .. }) => {
            return Some(is_android);
        }
        Some(app) => Some(app.entry.name.clone()),
        None => {
            let store = sys.flatpaks.iter().find(|a| a.id == id);
            store.map(|a| a.name.clone())
        }
    };
    let name = name
        .or_else(|| Some(player?.label().to_string()))
        .unwrap_or(id);
    Some((Kind::Background, entry, name))
}

/// What the processes are told apart by. (A window of its own doesn't make a
/// program of its own: Steam opens some from one process.)
pub fn known(cards: &[Card], home: &[AppView]) -> Known {
    let pids = |app: bool| {
        let of = cards.iter().filter(move |c| c.entry.is_some() == app);
        of.filter_map(|c| c.pid)
    };
    let package = |v: &AppView| match &v.entry.source {
        AppSource::Android { package } => Some((v.entry.id.clone(), package.clone())),
        _ => None,
    };
    Known {
        packages: home.iter().filter_map(package).collect(),
        own: pids(false)
            .filter(|p| !pids(true).any(|a| a == *p))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::AppEntry;
    use crate::desk::Place;

    fn home() -> Vec<AppView> {
        let app = |id: &str, source| AppView {
            entry: AppEntry {
                id: id.into(),
                name: id.to_uppercase(),
                subtitle: String::new(),
                icon: String::new(),
                accent: String::new(),
                command: id.into(),
                singleton: true,
                icon_path: None,
                source,
            },
            installed: true,
            running: true,
        };
        let flatpak = |app_id: &str| AppSource::Flatpak {
            app_id: app_id.into(),
        };
        vec![
            app("modrinth", flatpak("com.modrinth.ModrinthApp")),
            app("firefox", flatpak("org.mozilla.firefox")),
            app(
                "android-tv-plex",
                AppSource::Android {
                    package: "com.plexapp.android".into(),
                },
            ),
            app("catfyn", AppSource::Configured),
        ]
    }

    fn card(entry: Option<usize>, app: &str, class: &str, pid: Option<u32>) -> Card {
        Card {
            place: Place::Window(1),
            entry,
            name: String::new(),
            title: None,
            app: app.into(),
            class: class.into(),
            pid,
            from: None,
            with: vec![],
        }
    }

    #[test]
    fn a_card_finds_what_it_uses() {
        let app = |id: &str| Part::App(id.into());
        let unit = "app-flatpak-org.mozilla.firefox-4711.scope".to_string();
        let parts = [
            app("modrinth"),
            Part::Own(17),
            app("catfyn-player"),
            app("android-tv-plex"),
            Part::Unit(unit.clone()),
            Part::Unit("app-flatpak-org.videolan.VLC-9.scope".into()),
        ];
        let running = Running {
            usage: Usage {
                parts: parts
                    .iter()
                    .zip(1..)
                    .map(|(p, memory)| {
                        (
                            p.clone(),
                            AppUsage {
                                memory,
                                ..AppUsage::default()
                            },
                        )
                    })
                    .collect(),
                ..Usage::default()
            },
            ..Running::default()
        };
        let uses = |c: Card| Some(running.uses(&c, &home())?.memory);
        assert_eq!(
            uses(card(Some(0), "modrinth", "ModrinthApp", None)),
            Some(1)
        );
        let game = |pid| card(None, "window:minecraft", "Minecraft* 1.21.4", pid);
        assert_eq!(uses(game(Some(17))), Some(2));
        // Nobody knows its process, or it has ended.
        assert_eq!(uses(game(None)), None);
        assert_eq!(uses(game(Some(18))), None);
        // Catfyn's film, whose player has a name of its own.
        let film = card(Some(3), "catfyn", "catfyn-player", None);
        assert_eq!(uses(film), Some(3));
        assert_eq!(uses(card(Some(2), "android-tv-plex", "", None)), Some(4));
        // Started for a link, with and without a place on Home.
        let firefox = "org.mozilla.firefox";
        assert_eq!(uses(card(Some(1), "firefox", firefox, None)), Some(5));
        let vlc = card(None, "window:org.videolan.vlc", "org.videolan.VLC", None);
        assert_eq!(uses(vlc), Some(6));
    }

    #[test]
    fn a_program_of_its_own_has_a_process_of_its_own() {
        let cards = [
            card(Some(0), "modrinth", "ModrinthApp", Some(5)),
            card(None, "window:minecraft", "Minecraft", Some(17)),
            // Another window of the launcher's own process.
            card(None, "window:modrinth-updater", "updater", Some(5)),
            card(None, "window:somewhere", "somewhere", None),
        ];
        let known = known(&cards, &home());
        assert_eq!(known.own, [17]);
        let plex = ("android-tv-plex".into(), "com.plexapp.android".into());
        assert_eq!(known.packages, [plex]);
    }
}
