//! What Steam does before it has a window: it downloads itself, and only its
//! log says so.

use crate::apps::AppEntry;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// As the Store has it.
pub const FLATPAK: &str = "com.valvesoftware.Steam";

const LOG: &str = ".local/share/Steam/logs/bootstrap_log.txt";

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

/// What this app's updater is doing, if it is Steam and has one at work.
pub fn step(app: &AppEntry, home: &Path) -> Option<Step> {
    let path = log_of(app, home)?;
    let mut log = std::fs::File::open(path).ok()?;
    let about = log.metadata().ok()?;
    if about.modified().ok()?.elapsed().unwrap_or_default() > SILENT {
        return None;
    }
    let _ = log.seek(SeekFrom::Start(about.len().saturating_sub(2048)));
    let mut end = Vec::new();
    log.read_to_end(&mut end).ok()?;
    last_step(&String::from_utf8_lossy(&end))
}

fn log_of(app: &AppEntry, home: &Path) -> Option<PathBuf> {
    match app.flatpak() {
        Some(id) => (id == FLATPAK).then(|| home.join(".var/app").join(id).join(LOG)),
        None => {
            let program = app.program();
            let steam = program.rsplit('/').next() == Some("steam");
            steam.then(|| home.join(LOG))
        }
    }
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
        let log = home.join(".var/app/com.valvesoftware.Steam").join(LOG);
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
}
