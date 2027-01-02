//! A game that reads the Wii Remotes itself gets them for as long as it is in
//! front: CatosTV's Dolphin (`dolphin/` in the repository).
//!
//! The kernel's Wii driver and a game can't both talk to a remote: each
//! switches it to what it needs itself. So for that time it belongs to the
//! kernel's general driver, which passes everything on and does nothing of
//! its own. The Bluetooth connection stays.
//!
//! | Who | What |
//! |-----|------|
//! | Dolphin | writes [`GAME`]: a game runs, and for which console |
//! | `catostv-inputd` | names the remotes to `wii-lend` (root, [`SOCKET`]), which moves them. When this connection ends, they all go back |
//! | | writes [`LENT`]: what Dolphin may open, player 1 first |
//! | | listens along ([`super::raw`]): Home held opens Quick settings |

use super::device::parse_hid_uevent;
use std::io;
use std::path::{Path, PathBuf};

/// In `$XDG_RUNTIME_DIR`, written by Dolphin while a game runs.
pub const GAME: &str = "catostv-game";
/// In `$XDG_RUNTIME_DIR`, for Dolphin: a device in each line.
pub const LENT: &str = "catostv-wii-lent";
/// In `$XDG_RUNTIME_DIR`, written by the shell: the app under Quick settings.
pub const UNDER: &str = "catostv-under";
const SIGUSR1: i32 = 10;
/// Where the helper is started by connecting (`catostv-wii-lend.socket`).
pub const SOCKET: &str = "/run/catostv-wii-lend.sock";

/// The game that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    /// The app it runs in, by its id on Home.
    pub app: String,
    pub pid: u32,
    /// It is a Wii game, which wants Wii Remotes. (GameCube games know none.)
    pub wii: bool,
    pub title: String,
}

/// Lines `name = value`.
pub fn parse_game(text: &str) -> Option<Game> {
    let value = |name: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == name)
            .map(|(_, v)| v.trim())
    };
    Some(Game {
        app: value("app").filter(|a| !a.is_empty())?.to_string(),
        pid: value("pid")?.parse().ok()?,
        wii: value("console") == Some("wii"),
        title: value("title").unwrap_or_default().to_string(),
    })
}

/// The game that runs now. `proc`: a Dolphin that crashed leaves its file.
pub fn game(runtime: &Path, proc: &Path) -> Option<Game> {
    let text = std::fs::read_to_string(runtime.join(GAME)).ok()?;
    parse_game(&text).filter(|g| proc.join(g.pid.to_string()).exists())
}

/// End it, back to the list of games. (A process that only has its number is
/// left alone: the signal would end it.)
pub fn end(game: &Game, proc: &Path) -> io::Result<()> {
    let name = std::fs::read_to_string(proc.join(format!("{}/comm", game.pid)))?;
    if name.trim_end() != "dolphin-emu" {
        return Err(io::ErrorKind::NotFound.into());
    }
    crate::process::send_signal(game.pid as i32, SIGUSR1)
}

/// How a remote is called at the kernel: `0005:057E:0306.0004`.
pub fn name(hid: &Path) -> Option<&str> {
    hid.file_name()?.to_str()
}

/// What lets somebody read the remote itself (`/dev/hidraw3`), if it belongs
/// to the general driver. `dev` is `/dev`.
pub fn device(hid: &Path, dev: &Path) -> Option<PathBuf> {
    let driver = std::fs::read_link(hid.join("driver")).ok()?;
    if driver.file_name()? != "hid-generic" {
        return None;
    }
    let mut all = std::fs::read_dir(hid.join("hidraw")).ok()?.flatten();
    Some(dev.join(all.next()?.file_name()))
}

/// It is still connected, whoever has it now.
pub fn is_there(hid: &Path) -> bool {
    let id = std::fs::read_to_string(hid.join("uevent")).unwrap_or_default();
    parse_hid_uevent(&id).is_some_and(|id| id.kind.is_remote())
}

/// Tell Dolphin what it may open.
pub fn tell(runtime: &Path, devices: &[PathBuf]) -> io::Result<()> {
    let file = runtime.join(LENT);
    if devices.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let lines: String = (devices.iter())
        .map(|d| format!("{}\n", d.display()))
        .collect();
    let new = file.with_extension("new");
    std::fs::write(&new, lines)?;
    std::fs::rename(&new, &file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn a_game_says_for_which_console_it_is() {
        let text = "app = dolphin\npid = 77\nconsole = wii\ntitle = A = B\n";
        let game_ = Game {
            app: "dolphin".into(),
            pid: 77,
            wii: true,
            title: "A = B".into(),
        };
        assert_eq!(parse_game(text), Some(game_.clone()));
        let cube = parse_game("pid=7\napp=dolphin\nconsole=gamecube\n").unwrap();
        assert!(!cube.wii && cube.title.is_empty());
        for bad in ["", "app = dolphin", "app =\npid = 7", "app = a\npid = x"] {
            assert_eq!(parse_game(bad), None, "{bad:?}");
        }
        // One that crashed.
        let t = TempDir::new("lend-game");
        t.write("run/catostv-game", text);
        let (run, proc) = (t.path().join("run"), t.path().join("proc"));
        assert_eq!(game(&run, &proc), None);
        t.write("proc/77/comm", "mpv\n");
        let other = game(&run, &proc).unwrap();
        assert_eq!(other, game_);
        assert!(end(&other, &proc).is_err(), "not Dolphin any more");
    }

    #[test]
    fn only_what_the_general_driver_has_can_be_read() {
        let t = TempDir::new("lend-hid");
        let hid = t.path().join("0005:057E:0306.0004");
        t.write("0005:057E:0306.0004/hidraw/hidraw3/dev", "");
        t.write(
            "0005:057E:0306.0004/uevent",
            "HID_ID=0005:0000057E:00000306\nHID_NAME=Nintendo RVL-CNT-01\n",
        );
        let dev = Path::new("/dev");
        assert_eq!(name(&hid), Some("0005:057E:0306.0004"));
        assert!(is_there(&hid) && !is_there(t.path()));
        // Between the two drivers.
        assert_eq!(device(&hid, dev), None);
        let link = |driver: &str| {
            let _ = std::fs::remove_file(hid.join("driver"));
            let to = format!("../../bus/hid/drivers/{driver}");
            std::os::unix::fs::symlink(to, hid.join("driver")).unwrap();
        };
        link("wiimote");
        assert_eq!(device(&hid, dev), None);
        link("hid-generic");
        assert_eq!(device(&hid, dev), Some("/dev/hidraw3".into()));
    }

    #[test]
    fn dolphin_reads_what_it_may_open() {
        let t = TempDir::new("lend-tell");
        let file = t.path().join(LENT);
        tell(t.path(), &[]).unwrap();
        tell(t.path(), &["/dev/hidraw3".into(), "/dev/hidraw1".into()]).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, "/dev/hidraw3\n/dev/hidraw1\n");
        tell(t.path(), &[]).unwrap();
        assert!(!file.exists());
    }
}
