//! What is open and what it uses, for Recents.

use crate::apps::AppSource;
use crate::desk::Card;
use crate::programs::{Known, Part, app_in_unit};
use crate::settings::AppView;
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
        mem_used: 0,
        mem_total: 0,
    },
};

impl Running {
    /// What this card's program is measured and ended by.
    pub fn part_of(&self, card: &Card, home: &[AppView]) -> Option<&Part> {
        let part = |part: Part| Some(self.usage.parts.get_key_value(&part)?.0);
        if let Some(own) = card.pid.and_then(|pid| part(Part::Own(pid))) {
            return Some(own);
        }
        let entry = card.entry.map(|i| &home[i].entry);
        let flatpak = match entry.map(|e| &e.source) {
            Some(AppSource::Flatpak { app_id }) => Some(app_id),
            _ => None,
        };
        let names = [
            Some(&card.app),
            entry.map(|e| &e.id),
            Some(&card.class),
            flatpak,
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
                    .map(|(p, rss)| (p.clone(), AppUsage { cpu: 0.0, rss }))
                    .collect(),
                ..Usage::default()
            },
            ..Running::default()
        };
        let uses = |c: Card| Some(running.uses(&c, &home())?.rss);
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
