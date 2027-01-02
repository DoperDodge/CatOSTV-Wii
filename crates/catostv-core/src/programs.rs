//! Which processes belong together, and ending them.
//!
//! Every app CatosTV starts carries `CATOSTV_APP_ID=<id>` in its environment
//! ([`crate::lifecycle`]), and everything it starts inherits that, also
//! through Flatpak, Steam's launcher or a shell script. So an app's processes
//! are found by that marker, not by the process tree, and a program that an
//! app has started belongs to the app. (Only Flatpak's own outermost process
//! gets no environment. It is in one unit with the others.) Where such a
//! program has a window of its own (a game out of its launcher), it counts by
//! itself, with all that it has started.
//!
//! What was started some other way, like the browser for a link in another
//! app, is kept apart by systemd: `app-flatpak-org.mozilla.firefox-4711.scope`.
//! Android runs in a container; on this side its apps' processes are named
//! after the package (`org.smarttube.stable`, `org.smarttube.stable:remote`).
//! The rest is CatosTV and the system.
//!
//! Only `/proc` is read: `stat` and `statm`, `environ` (the processes of this
//! user; those of others are skipped), `cmdline` and `cgroup`.

use crate::process::{SIGKILL, SIGTERM, send_signal};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

/// Bytes per memory page on the TV's x86-64 kernels.
const PAGE: u64 = 4096;

/// Something that runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    /// An app with all that it has started.
    App(String),
    /// A program of its own that an app has started: its first process.
    Own(u32),
    /// Started by something else: what systemd calls it.
    Unit(String),
    /// Android, without the apps in it that count as apps.
    Android,
}

/// What is known beforehand.
#[derive(Debug, Clone, Default)]
pub struct Known {
    /// App id → package, of Android's apps.
    pub packages: Vec<(String, String)>,
    /// First processes of programs of their own.
    pub own: Vec<u32>,
}

/// A process that belongs to something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub part: Part,
    /// CPU time so far (ticks), and memory (bytes).
    pub ticks: u64,
    pub memory: u64,
}

/// Parent, CPU ticks (user + system) from `/proc/<pid>/stat`. The command
/// name in parentheses may itself contain spaces and parentheses, so fields
/// are counted from the last `)`.
pub fn parse_stat(stat: &str) -> Option<(u32, u64)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    // After ")": state(0) ppid(1) … utime(11) stime(12).
    let utime: u64 = f.get(11)?.parse().ok()?;
    let stime: u64 = f.get(12)?.parse().ok()?;
    Some((f.get(1)?.parse().ok()?, utime + stime))
}

/// The pages a process has for itself, from `/proc/<pid>/statm`: the resident
/// ones (second field) without files and what else it shares (third).
pub fn parse_statm_pages(statm: &str) -> Option<u64> {
    let field = |n| statm.split_whitespace().nth(n)?.parse::<u64>().ok();
    Some(field(1)?.saturating_sub(field(2)?))
}

/// The app that has started this process, by its mark.
pub fn mark(pid: u32) -> Option<String> {
    marked(&std::fs::read(format!("/proc/{pid}/environ")).ok()?)
}

fn marked(environ: &[u8]) -> Option<String> {
    let id = var(environ, b"CATOSTV_APP_ID=").filter(|id| !id.is_empty())?;
    Some(String::from_utf8_lossy(id).into_owned())
}

fn var<'a>(environ: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut vars = environ.split(|b| *b == 0);
    vars.find_map(|var| var.strip_prefix(key))
}

/// The program's own name. (Wine's have a path of Windows.)
pub fn name(pid: u32) -> Option<String> {
    named(&std::fs::read(format!("/proc/{pid}/cmdline")).ok()?)
}

fn named(cmdline: &[u8]) -> Option<String> {
    let first = cmdline.split(|b| *b == 0).next()?;
    let name = first.rsplit(|b| b"/\\".contains(b)).next()?;
    (!name.is_empty()).then(|| String::from_utf8_lossy(name).into_owned())
}

/// Steam has started this process as a game: it says which one.
pub fn is_of_steam(pid: u32) -> bool {
    let environ = std::fs::read(format!("/proc/{pid}/environ"));
    environ.is_ok_and(|e| a_game(&e))
}

fn a_game(environ: &[u8]) -> bool {
    var(environ, b"SteamAppId=").is_some_and(|n| !n.is_empty() && n != b"0")
}

/// The app that carries this process along, or an Android package named by its
/// first argument.
fn app_of(environ: &[u8], cmdline: &[u8], packages: &[(String, String)]) -> Option<String> {
    if let Some(id) = marked(environ) {
        return Some(id);
    }
    let argv0 = cmdline.split(|b| *b == 0).next().unwrap_or_default();
    let argv0 = std::str::from_utf8(argv0).ok()?;
    let is = |pkg: &str| {
        let rest = argv0.strip_prefix(pkg);
        rest.is_some_and(|r| r.is_empty() || r.starts_with(':'))
    };
    let (id, _) = packages.iter().find(|(_, pkg)| is(pkg))?;
    Some(id.clone())
}

/// … or what systemd or Android's container says (`/proc/<pid>/cgroup`).
fn part_of(cgroup: &str) -> Option<Part> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    if path.starts_with("/lxc.payload.waydroid") {
        return Some(Part::Android);
    }
    // (What is started over D-Bus is a service of some program, mostly.)
    let unit = path.split('/').find(|u| {
        let ends = u.ends_with(".scope") || u.ends_with(".service");
        ends && u.starts_with("app-") && !u.starts_with("app-dbus")
    })?;
    Some(Part::Unit(unit.to_string()))
}

/// The id of the app in such a unit: `app[-<launcher>]-<id>-<number>.scope`
/// or `app[-<launcher>]-<id>[@<something>].service`, where a `-` in a name is
/// written `\x2d`.
pub fn app_in_unit(unit: &str) -> String {
    let name = unit.strip_prefix("app-").unwrap_or(unit);
    let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
    let name = name.split('@').next().unwrap_or(name);
    let mut parts: Vec<&str> = name.split('-').collect();
    let number = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    if parts.len() > 1 && parts.last().is_some_and(number) {
        parts.pop();
    }
    let dotted = parts.iter().rev().find(|p| p.contains('.'));
    let id = dotted.or(parts.last()).copied().unwrap_or_default();
    id.replace("\\x2d", "-")
}

/// (A name in it may be cut in the middle of a character.)
fn text(file: &Path) -> Option<String> {
    let bytes = std::fs::read(file).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Everything that belongs to something, with what it uses.
pub fn processes(proc: &Path, known: &Known) -> Vec<Process> {
    let Ok(dir) = std::fs::read_dir(proc) else {
        return vec![];
    };
    let mut parents = HashMap::new();
    let mut all = Vec::new();
    // Whose a unit is, if something in it says so.
    let mut owners = HashMap::new();
    for entry in dir.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let bytes = |file: &str| std::fs::read(entry.path().join(file)).unwrap_or_default();
        let text = |file: &str| text(&entry.path().join(file));
        let Some((parent, ticks)) = text("stat").and_then(|s| parse_stat(&s)) else {
            continue;
        };
        parents.insert(pid, parent);
        let app = app_of(&bytes("environ"), &bytes("cmdline"), &known.packages);
        let app = app.map(Part::App);
        let group = text("cgroup").and_then(|s| part_of(&s));
        if let (Some(app), Some(unit @ Part::Unit(_))) = (&app, &group) {
            owners.insert(unit.clone(), app.clone());
        }
        let Some(part) = app.or(group) else { continue };
        let pages = text("statm").and_then(|s| parse_statm_pages(&s));
        all.push(Process {
            pid,
            part,
            ticks,
            memory: pages.unwrap_or_default() * PAGE,
        });
    }
    for p in &mut all {
        if let Some(app) = owners.get(&p.part) {
            p.part = app.clone();
        }
    }
    if !known.own.is_empty() {
        for p in &mut all {
            let line = std::iter::successors(Some(p.pid), |pid| parents.get(pid).copied());
            if let Some(first) = line.take(64).find(|pid| known.own.contains(pid)) {
                p.part = Part::Own(first);
            }
        }
    }
    all
}

/// A process, and when it started: numbers are given out again.
pub type Id = (u32, u64);

/// What runs of this app outside of this process group.
pub fn apart(app: &str, group: u32) -> Vec<Id> {
    let part = Part::App(app.into());
    let all = pids(Path::new("/proc"), &part, &Known::default()).into_iter();
    all.filter_map(|pid| {
        let (its, started) = group_and_start(pid)?;
        (its != group).then_some((pid, started))
    })
    .collect()
}

pub fn runs((pid, started): Id) -> bool {
    group_and_start(pid).is_some_and(|(_, s)| s == started)
}

/// (`None` too if only its parent has still to take note of its end.)
fn group_and_start(pid: u32) -> Option<(u32, u64)> {
    let stat = text(Path::new(&format!("/proc/{pid}/stat")))?;
    let f: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
    // After ")": state(0) ppid(1) group(2) … start(19).
    let over = ["Z", "X"].contains(f.first()?);
    (!over).then_some((f.get(2)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

fn pids(proc: &Path, part: &Part, known: &Known) -> Vec<u32> {
    let all = processes(proc, known).into_iter();
    all.filter(|p| p.part == *part).map(|p| p.pid).collect()
}

/// Ask all of it to end. `false`: it doesn't run.
pub fn close(part: &Part, known: &Known) -> bool {
    let all = pids(Path::new("/proc"), part, known);
    for pid in &all {
        let _ = send_signal(*pid as i32, SIGTERM);
    }
    !all.is_empty()
}

/// End all of it at once, an app with everything that it has started. What it
/// starts meanwhile goes with it. `false`: something of it is still there.
pub fn stop(part: &Part, known: &Known) -> bool {
    let own = match part {
        Part::App(_) => vec![],
        _ => known.own.clone(),
    };
    let known = &Known {
        packages: known.packages.clone(),
        own,
    };
    for _ in 0..10 {
        let all = pids(Path::new("/proc"), part, known);
        if all.is_empty() {
            return true;
        }
        for pid in all {
            let _ = send_signal(pid as i32, SIGKILL);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::process::{Child, Command, Stdio};

    struct Proc(TempDir);

    impl Proc {
        fn add(&self, pid: u32, parent: u32, environ: &str, cmdline: &str, cgroup: &str) {
            let dir = self.0.path().join(pid.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            let write = |file: &str, text: &str| std::fs::write(dir.join(file), text).unwrap();
            write(
                "stat",
                &format!("{pid} (a (b) c) S {parent} 1 1 0 0 -1 0 0 0 0 7 3 0 0 20 0"),
            );
            write("statm", "9 2 1 1 0 1 0");
            write("environ", &environ.replace(' ', "\0"));
            write("cmdline", &cmdline.replace(' ', "\0"));
            write("cgroup", &format!("0::{cgroup}\n"));
        }

        fn parts(&self, known: &Known) -> Vec<(u32, Part)> {
            let mut all: Vec<_> = processes(self.0.path(), known)
                .into_iter()
                .map(|p| (p.pid, p.part))
                .collect();
            all.sort();
            all
        }
    }

    #[test]
    fn stat_survives_odd_names() {
        let s =
            "1409 (org.smart tube) (x)) S 103 103 0 0 -1 4194624 1 0 0 0 6179 2192 0 0 10 -10 120";
        assert_eq!(parse_stat(s), Some((103, 6179 + 2192)));
        assert_eq!(parse_stat("garbage"), None);
        // 300 of 2048 pages are shared with others.
        assert_eq!(parse_statm_pages("123456 2048 300 1 0 9000 0"), Some(1748));
        assert_eq!(parse_statm_pages("9 2"), None);
    }

    #[test]
    fn steams_games_say_so() {
        let game = |environ: &str| a_game(environ.replace(' ', "\0").as_bytes());
        assert!(game("HOME=/home/a SteamAppId=2229830 SteamGameId=2229830"));
        // (Steam's own programs, and one of another app.)
        for other in ["", "SteamAppId=", "SteamAppId=0", "NoSteamAppId=7"] {
            assert!(!game(other), "{other}");
        }
    }

    #[test]
    fn a_program_has_a_name() {
        let name = |cmdline: &str| named(cmdline.replace(' ', "\0").as_bytes());
        assert_eq!(name("/usr/bin/foot -a x").as_deref(), Some("foot"));
        let wine = r"Z:\home\tv\common\RA3.exe -ui";
        assert_eq!(name(wine).as_deref(), Some("RA3.exe"));
        assert_eq!((name(""), name("/usr/")), (None, None));
    }

    #[test]
    fn a_game_out_of_its_launcher_is_a_program_of_its_own() {
        let proc = Proc(TempDir::new("programs"));
        let session = "/user.slice/user-1000.slice/session-1.scope";
        let apps = "/user.slice/user-1000.slice/user@1000.service/app.slice";
        proc.add(1, 0, "", "/sbin/init", "/init.scope");
        proc.add(40, 1, "HOME=/home/tv", "catostv-shell", session);
        // Modrinth, its game, and what the game has started.
        let env = "PATH=/bin CATOSTV_APP_ID=modrinth LANG=C";
        let slice = format!("{apps}/app-com.modrinth.ModrinthApp.slice");
        let flatpak = format!("{slice}/app-flatpak-com.modrinth.ModrinthApp-50.scope");
        // (What Flatpak starts first gets no environment.)
        proc.add(50, 40, "", "bwrap --args 43", &flatpak);
        proc.add(51, 50, env, "ModrinthApp", &flatpak);
        proc.add(52, 51, env, "java -jar", &flatpak);
        proc.add(53, 52, env, "sh -c", &flatpak);
        // A browser that a portal has started, and a service.
        let fox = format!("{apps}/app-flatpak-org.mozilla.firefox-70.scope");
        proc.add(70, 1, "", "firefox", &fox);
        let bus =
            format!("{apps}/app-dbus\\x2d:1.2\\x2dorg.a11y.slice/dbus-:1.2-org.a11y@0.service");
        proc.add(71, 1, "", "at-spi2-registryd", &bus);
        // Android: an app that is on Home, and the rest of it.
        let lxc = "/lxc.payload.waydroid";
        proc.add(80, 1, "", "/system/bin/init", lxc);
        proc.add(81, 80, "", "org.smarttube.stable:remote", lxc);
        proc.add(82, 80, "", "org.smarttube.stablex", lxc);

        let mut known = Known {
            packages: vec![("android-tube".into(), "org.smarttube.stable".into())],
            own: vec![],
        };
        let app = |id: &str| Part::App(id.into());
        let unit = |name: &str| Part::Unit(name.into());
        let want = |game: Part| {
            vec![
                (50, app("modrinth")),
                (51, app("modrinth")),
                (52, game.clone()),
                (53, game),
                (70, unit("app-flatpak-org.mozilla.firefox-70.scope")),
                (80, Part::Android),
                (81, app("android-tube")),
                (82, Part::Android),
            ]
        };
        assert_eq!(proc.parts(&known), want(app("modrinth")));
        known.own = vec![52, 999];
        assert_eq!(proc.parts(&known), want(Part::Own(52)));
        let java = processes(proc.0.path(), &known)
            .into_iter()
            .find(|p| p.pid == 52)
            .unwrap();
        assert_eq!((java.ticks, java.memory), (10, PAGE));
        assert!(processes(&proc.0.path().join("none"), &known).is_empty());
    }

    /// The kernel cuts names at 15 bytes, also in the middle of a character.
    #[test]
    fn a_name_that_is_cut_hides_no_program() {
        let proc = Proc(TempDir::new("programs-names"));
        proc.add(7, 1, "CATOSTV_APP_ID=lutris", "wine", "/init.scope");
        let stat = [
            &b"7 (Die Schlacht V\xc3"[..],
            b") S 1 1 1 0 0 -1 0 0 0 0 7 3 0 0 20 0",
        ];
        std::fs::write(proc.0.path().join("7/stat"), stat.concat()).unwrap();
        let lutris = Part::App("lutris".into());
        assert_eq!(proc.parts(&Known::default()), [(7, lutris)]);
    }

    #[test]
    fn units_say_which_app_is_in_them() {
        for (unit, app) in [
            (
                "app-flatpak-org.mozilla.firefox-4711.scope",
                "org.mozilla.firefox",
            ),
            (
                "app-flatpak-com.valvesoftware.Steam-1.scope",
                "com.valvesoftware.Steam",
            ),
            (
                "app-gnome-org.gnome.Nautilus-77.scope",
                "org.gnome.Nautilus",
            ),
            (
                r"app-net.lutris.Lutris\x2dX@4f2a.service",
                "net.lutris.Lutris-X",
            ),
            (r"app-flatpak-io.itch.itch-12.scope", "io.itch.itch"),
            (r"app-foot\x2dserver.service", "foot-server"),
            ("app-steam-12.scope", "steam"),
        ] {
            assert_eq!(app_in_unit(unit), app, "{unit}");
        }
    }

    fn start(marker: &str, script: &str) -> Child {
        Command::new("sh")
            .args(["-c", script])
            .env("CATOSTV_APP_ID", marker)
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// With real processes: the one that doesn't want to end, too, and only
    /// those that are meant.
    #[test]
    fn it_ends_with_all_that_it_has_started() {
        let id = format!("stop-test-{}", std::process::id());
        let (part, known) = (Part::App(id.clone()), Known::default());
        let mut other = start(&format!("{id}-2"), "exec sleep 30");
        let mut app = start(&id, "trap : TERM; sleep 30 & sleep 30 & wait; sleep 30");
        let there = |n| {
            let found = || pids(Path::new("/proc"), &part, &known).len();
            (0..200).any(|_| {
                std::thread::sleep(Duration::from_millis(10));
                found() == n
            })
        };
        assert!(there(3), "the script and two it has started");
        assert_eq!(mark(app.id()), Some(id.clone()));
        // The script ends neither when asked nor without its children …
        assert!(close(&part, &known));
        assert!(there(2), "the script, and the next one it has started");
        // … so it has to go.
        let wait = std::thread::spawn(move || app.wait());
        assert!(stop(&part, &known));
        assert!(!wait.join().unwrap().unwrap().success());
        assert!(!close(&part, &known), "nothing is left");
        assert!(other.try_wait().unwrap().is_none(), "the other one runs on");
        let _ = other.kill();
        let _ = other.wait();
    }

    /// An app that is stopped takes the game along that has a card of its own.
    #[test]
    fn a_launcher_is_stopped_with_its_game() {
        let id = format!("launcher-test-{}", std::process::id());
        let mut launcher = start(&id, "exec sleep 30");
        let mut game = start(&id, "exec sleep 30");
        let known = Known {
            own: vec![game.id()],
            ..Known::default()
        };
        let (app, own) = (Part::App(id), Part::Own(game.id()));
        let there = |part: &Part| !pids(Path::new("/proc"), part, &known).is_empty();
        assert!((0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            there(&app) && there(&own)
        }));
        let wait = [&mut launcher, &mut game];
        std::thread::scope(|s| {
            for child in wait {
                s.spawn(|| child.wait());
            }
            assert!(stop(&app, &known));
        });
        assert!(!there(&own));
    }
}
