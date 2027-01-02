//! Steam: how it opens, and what it does before it has a window (it downloads
//! itself, and only its logs say so).

use crate::apps::AppEntry;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// As the Store has it.
pub const FLATPAK: &str = "com.valvesoftware.Steam";

/// Makes it open in Big Picture, its interface for a TV.
const BIG: &str = "-gamepadui";

const LOGS: &str = ".local/share/Steam/logs";

/// With nothing new in its log for so long, it does something else.
const SILENT: Duration = Duration::from_secs(120);

/// A step of its updater.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// In MB.
    Download {
        done: u32,
        all: u32,
    },
    Unpack,
    Install,
}

/// Whether this app opens in Big Picture. Only Steam has one.
pub fn opens_big(app: &AppEntry, chosen: Option<bool>) -> Option<bool> {
    let as_it_is = || app.command.split_whitespace().any(|word| word == BIG);
    is_steam(app).then(|| chosen.unwrap_or_else(as_it_is))
}

/// The app, and Steam the way that was chosen.
pub fn as_chosen(app: &AppEntry, chosen: Option<bool>) -> AppEntry {
    let mut app = app.clone();
    if let (Some(big), Some(_)) = (opens_big(&app, chosen), chosen) {
        let words = app.command.split(' ').filter(|word| *word != BIG);
        let words = words.chain(big.then_some(BIG));
        app.command = words.collect::<Vec<_>>().join(" ");
    }
    app
}

/// What this app's updater is doing, if it is Steam and has one at work.
pub fn step(app: &AppEntry, home: &Path) -> Option<Step> {
    let log = logs_of(app, home)?.join("bootstrap_log.txt");
    let written = log.metadata().ok()?.modified().ok()?;
    if written.elapsed().unwrap_or_default() > SILENT {
        return None;
    }
    last_step(&end_of(&log)?)
}

/// It is Steam, and it has ended because it met itself: after an update it
/// starts anew, and takes the window of that update for another Steam if it
/// hasn't gone by then. On a slow disk that happens. Nobody is told.
pub fn met_itself(app: &AppEntry, home: &Path) -> bool {
    let log = logs_of(app, home).map(|logs| logs.join("console-linux.txt"));
    let said = |line: &str| {
        let says = |what| line.contains(what);
        let met = says("Steam is already running, exiting");
        (met || says("Startup - Steam Client launched")).then_some(met)
    };
    let end = log.and_then(|log| end_of(&log)).unwrap_or_default();
    end.lines().rev().find_map(said) == Some(true)
}

fn is_steam(app: &AppEntry) -> bool {
    match app.flatpak() {
        Some(id) => id == FLATPAK,
        None => app.program().rsplit('/').next() == Some("steam"),
    }
}

fn logs_of(app: &AppEntry, home: &Path) -> Option<PathBuf> {
    let flatpak = || app.flatpak().map(|id| home.join(".var/app").join(id));
    is_steam(app).then(|| flatpak().unwrap_or_else(|| home.into()).join(LOGS))
}

/// The last lines of a log. (The first of them may be cut off.)
fn end_of(log: &Path) -> Option<String> {
    let mut log = std::fs::File::open(log).ok()?;
    let length = log.metadata().ok()?.len();
    let _ = log.seek(SeekFrom::Start(length.saturating_sub(4096)));
    let mut end = Vec::new();
    log.read_to_end(&mut end).ok()?;
    Some(String::from_utf8_lossy(&end).into_owned())
}

/// The step that was begun last, if it is not over.
fn last_step(log: &str) -> Option<Step> {
    let said = |line: &str| -> Option<Option<Step>> {
        let text = line.split_once("] ")?.1;
        if let Some(rest) = text.strip_prefix("Downloading update (") {
            let (done, all) = rest.strip_suffix(" KB)...")?.split_once(" of ")?;
            let mb = |n: &str| Some(n.replace(',', "").parse::<u32>().ok()? / 1000);
            let (done, all) = (mb(done)?, mb(all)?);
            return Some(Some(Step::Download { done, all }));
        }
        match text {
            "Extracting package..." => Some(Some(Step::Unpack)),
            "Installing update..." => Some(Some(Step::Install)),
            "Shutdown" => Some(None),
            _ => text.starts_with("Startup").then_some(None),
        }
    };
    log.lines().rev().find_map(said)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::AppSource;

    #[test]
    fn steam_opens_as_it_was_chosen() {
        let app = |command: &str| AppEntry {
            id: "x".into(),
            name: "X".into(),
            subtitle: String::new(),
            icon: "X".into(),
            accent: "blue".into(),
            command: command.into(),
            singleton: true,
            icon_path: None,
            source: AppSource::Configured,
        };
        let store = "flatpak run --branch=stable com.valvesoftware.Steam";
        for (command, chosen, big, then) in [
            (store, None, false, store),
            (store, Some(false), false, store),
            (
                store,
                Some(true),
                true,
                "flatpak run --branch=stable com.valvesoftware.Steam -gamepadui",
            ),
            ("steam -gamepadui", None, true, "steam -gamepadui"),
            ("steam -gamepadui", Some(true), true, "steam -gamepadui"),
            (
                "/usr/bin/steam -gamepadui -silent",
                Some(false),
                false,
                "/usr/bin/steam -silent",
            ),
        ] {
            let steam = app(command);
            assert_eq!(opens_big(&steam, chosen), Some(big), "{command} {chosen:?}");
            assert_eq!(as_chosen(&steam, chosen).command, then);
        }
        for other in ["firefox", "flatpak run org.example.App", "steamlink"] {
            assert_eq!(opens_big(&app(other), Some(true)), None);
            assert_eq!(as_chosen(&app(other), Some(true)).command, other);
        }
    }

    /// From a real first start.
    const LOG_TEXT: &str = "\
[2027-01-02 00:21:52] Startup - updater built Jun 24 2026 23:24:37
[2027-01-02 00:21:52] Verifying installation...
[2027-01-02 00:21:52] Downloading Update...
[2027-01-02 00:21:53] Manifest download: finished
[2027-01-02 00:21:54] Downloading update (19,155 of 504,927 KB)...
[2027-01-02 00:21:59] Downloading update (422,462 of 504,927 KB)...
[2027-01-02 00:22:00] Downloaded package: https://client-update.steamstatic.com/x.zip
[2027-01-02 00:22:02] Download Complete.
[2027-01-02 00:22:02] Extracting package...
[2027-01-02 00:22:29] Installing update...
[2027-01-02 00:22:35] Cleaning up...
[2027-01-02 00:22:35] Update complete, launching...
[2027-01-02 00:22:35] Shutdown
";

    fn steam() -> AppEntry {
        AppEntry {
            id: "flatpak-com-valvesoftware-steam".into(),
            name: "Steam".into(),
            subtitle: String::new(),
            icon: String::new(),
            accent: String::new(),
            command: "flatpak run --branch=stable com.valvesoftware.Steam".into(),
            singleton: true,
            icon_path: None,
            source: AppSource::Flatpak {
                app_id: FLATPAK.into(),
            },
        }
    }

    #[test]
    fn steam_says_what_it_does_before_it_has_a_window() {
        let until = |last: &str| {
            let end = LOG_TEXT.find(last).unwrap() + last.len();
            last_step(&LOG_TEXT[..end])
        };
        assert_eq!(until("installation..."), None);
        let (done, all) = (19, 504);
        let first = until("(19,155 of 504,927 KB)...");
        assert_eq!(first, Some(Step::Download { done, all }));
        let done = 422;
        assert_eq!(until("x.zip"), Some(Step::Download { done, all }));
        assert_eq!(until("Extracting package..."), Some(Step::Unpack));
        assert_eq!(until("Cleaning up..."), Some(Step::Install));
        assert_eq!(until("Shutdown"), None, "it is over");
        let again = format!("{LOG_TEXT}[2027-01-02 00:22:39] Startup - Steam Client launched\n");
        assert_eq!(last_step(&again), None);
        assert_eq!(last_step("cut off] Downloading update (19,1"), None);
    }

    #[test]
    fn the_log_is_read_where_this_steam_keeps_it() {
        let home = std::env::temp_dir().join(format!("catostv-steam-{}", std::process::id()));
        let app = steam();
        assert_eq!(step(&app, &home), None);
        let logs = home.join(".var/app/com.valvesoftware.Steam").join(LOGS);
        let log = logs.join("bootstrap_log.txt");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        let end = LOG_TEXT.find("[2027-01-02 00:22:29]").unwrap();
        let old = "[2027-01-01 00:00:00] Something else.\n".repeat(200);
        std::fs::write(&log, format!("{old}{}", &LOG_TEXT[..end])).unwrap();
        assert_eq!(step(&app, &home), Some(Step::Unpack));
        // Entered by hand.
        let by_hand = AppEntry {
            source: AppSource::Configured,
            ..steam()
        };
        assert_eq!(step(&by_hand, &home), Some(Step::Unpack));
        let other = AppEntry {
            command: "steam -gamepadui".into(),
            ..by_hand.clone()
        };
        assert_eq!(step(&other, &home), None, "it keeps its log elsewhere");
        let firefox = AppEntry {
            command: "flatpak run org.mozilla.firefox".into(),
            ..by_hand
        };
        assert_eq!(step(&firefox, &home), None);
        // Yesterday's.
        let file = std::fs::File::options().write(true).open(&log).unwrap();
        let old = std::time::SystemTime::now() - 2 * SILENT;
        file.set_modified(old).unwrap();
        assert_eq!(step(&app, &home), None);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn steam_may_take_itself_for_another_one() {
        // From a real first start, on a busy computer.
        let launched = "[2027-01-02 04:07:31] [2027-01-02 04:07:31] \
                        Startup - Steam Client launched with: 'steam' '-srt-logger-opened'\n";
        let met = "\
[2027-01-02 04:07:31] [2027-01-02 04:07:31] Shutdown
[2027-01-02 04:07:31] ReexecSteamLinux: re-launching steam in SteamRT runtime
[2027-01-02 04:07:33] Steam is already running, exiting (command line was forwarded).
[2027-01-02 04:07:33] ReexecSteamLinux: exiting
[2027-01-02 04:07:35] [2027-01-02 04:07:31] Using update UI: sdl
[2027-01-02 04:07:35] [2027-01-02 04:07:35] No more messages are expected - exiting
";
        let home = crate::testutil::TempDir::new("steam-met");
        let app = steam();
        assert!(!met_itself(&app, home.path()));
        let logs = home.path().join(".var/app").join(FLATPAK).join(LOGS);
        std::fs::create_dir_all(&logs).unwrap();
        let says = |text: &str| {
            std::fs::write(logs.join("console-linux.txt"), text).unwrap();
            met_itself(&app, home.path())
        };
        assert!(says(&format!("{launched}{met}")));
        assert!(!says(launched));
        // That was the time before.
        assert!(!says(&format!("{launched}{met}{launched}")));
    }
}
