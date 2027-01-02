//! App lifecycle manager: launch, track, close and detect crashes.
//!
//! Every app is started directly (no shell) in its **own process group**.
//! The group id lets CatosTV:
//!
//! * know an app is still running even if its launcher process exits after
//!   starting the real program (common for `steam`, `spotify-launcher`);
//! * close the whole app (SIGTERM to the group, SIGKILL after a grace period);
//!   of a Flatpak also what its portal has started apart from the group;
//! * reap every child, so no zombie processes accumulate in the shell.
//!
//! Window focus is not handled here, see [`crate::compositor`] for how the
//! shell switches the compositor between the CatosTV and App workspaces.

use crate::apps::AppEntry;
use crate::error::{Error, Result};
use crate::process::{SIGKILL, SIGTERM, send_signal, signal_group};
use crate::programs;
use crate::wiimote;
use std::collections::HashMap;
use std::fs::File;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// How long a closing app gets after SIGTERM before SIGKILL.
pub const CLOSE_GRACE: Duration = Duration::from_secs(5);

const EPERM: i32 = 1;

/// True if any process in the group still exists.
fn group_alive(pgid: i32) -> bool {
    match signal_group(pgid, 0) {
        Ok(()) => true,
        Err(e) => e.raw_os_error() == Some(EPERM),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppState {
    NotRunning,
    Running,
    /// Close requested; waiting for the process group to exit.
    Closing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LifecycleEvent {
    /// The app ended on its own with success.
    Exited { id: String },
    /// The app ended on its own with a failure exit code or signal.
    Crashed { id: String, reason: String },
    /// The app ended after CatosTV asked it to close.
    Closed { id: String },
}

impl LifecycleEvent {
    pub fn id(&self) -> &str {
        match self {
            Self::Exited { id } | Self::Crashed { id, .. } | Self::Closed { id } => id,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchResult {
    Started,
    /// Singleton app already running; the caller should resume it instead.
    AlreadyRunning,
}

struct Tracked {
    child: Option<Child>,
    /// Further starts of it ([`AppManager::start_again`]).
    again: Vec<Child>,
    since: Instant,
    pgid: i32,
    leader_status: Option<ExitStatus>,
    closing_since: Option<Instant>,
    killed: bool,
    /// Replaced by a new instance while it was closing: its end is not
    /// reported under the app's id (that is the new instance now).
    superseded: bool,
    /// Flatpak's portal may have started it anew, as something of its own
    /// (Steam does that the first time).
    flatpak: bool,
    /// What there was of that when it was asked to close. Its turn comes when
    /// the group has gone: a browser ends such parts itself.
    apart: Vec<programs::Id>,
    apart_asked: bool,
}

impl Tracked {
    fn new(child: Option<Child>, pgid: i32) -> Self {
        Self {
            child,
            again: vec![],
            since: Instant::now(),
            pgid,
            leader_status: None,
            closing_since: None,
            killed: false,
            superseded: false,
            flatpak: false,
            apart: vec![],
            apart_asked: false,
        }
    }

    fn signal_apart(&self, signal: i32) {
        for (pid, _) in &self.apart {
            let _ = send_signal(*pid as i32, signal);
        }
    }
}

/// Tracks running apps. Call [`AppManager::poll`] regularly (the shell does
/// it a few times per second).
#[derive(Default)]
pub struct AppManager {
    tracked: HashMap<String, Tracked>,
    log_dir: Option<PathBuf>,
    /// Where the process group of every running app is written ("<pgid>
    /// <id>" per line), so the next shell can stop what this one leaves
    /// behind ([`Self::recover`]).
    record: Option<PathBuf>,
}

/// The record of running apps the shell keeps in the runtime folder.
pub fn record_path() -> PathBuf {
    crate::env::runtime_dir().join("catostv-apps")
}

fn read_groups(record: &Path) -> Vec<(i32, String)> {
    std::fs::read_to_string(record)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (pgid, id) = l.split_once(' ')?;
            let pgid: i32 = pgid.parse().ok()?;
            (pgid > 1).then(|| (pgid, id.to_string()))
        })
        .filter(|(pgid, _)| group_alive(*pgid))
        .collect()
}

fn stop_groups(groups: &[(i32, String)]) {
    for (pgid, _) in groups {
        let _ = signal_group(*pgid, SIGTERM);
    }
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until && groups.iter().any(|(p, _)| group_alive(*p)) {
        std::thread::sleep(Duration::from_millis(100));
    }
    for (pgid, _) in groups {
        if group_alive(*pgid) {
            let _ = signal_group(*pgid, SIGKILL);
        }
    }
}

impl AppManager {
    /// `log_dir`: where each app's stdout/stderr is written as `<id>.log`
    /// (the previous launch is kept as `<id>.previous.log`). `None` discards output.
    pub fn new(log_dir: Option<PathBuf>) -> Self {
        Self {
            tracked: HashMap::new(),
            log_dir,
            record: None,
        }
    }

    /// Recover an Android session that still has its display connection.
    /// Other apps left behind are closed so they cannot block the interface.
    pub fn recover(&mut self, path: PathBuf, keep: Option<&str>) -> Vec<String> {
        let mut groups = read_groups(&path);
        if let Some(index) = groups.iter().position(|(_, id)| Some(id.as_str()) == keep) {
            let (pgid, id) = groups.swap_remove(index);
            self.tracked.insert(id, Tracked::new(None, pgid));
        }
        stop_groups(&groups);
        self.record = Some(path);
        self.write_record();
        groups.into_iter().map(|(_, id)| id).collect()
    }

    fn write_record(&self) {
        let Some(path) = &self.record else { return };
        let text: String = self
            .tracked
            .iter()
            .map(|(id, t)| format!("{} {}\n", t.pgid, id.split('#').next().unwrap_or(id)))
            .collect();
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    pub fn state(&self, id: &str) -> AppState {
        match self.tracked.get(id) {
            None => AppState::NotRunning,
            Some(t) if t.closing_since.is_some() => AppState::Closing,
            Some(_) => AppState::Running,
        }
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.state(id) == AppState::Running
    }

    pub fn running_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .tracked
            .iter()
            .filter(|(_, t)| t.closing_since.is_none())
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort();
        ids
    }

    pub fn launch(&mut self, app: &AppEntry) -> Result<LaunchResult> {
        // Still running: bring it forward. Still closing (asked to close a
        // moment ago, to start it again with something else): start the new
        // one now and let the old one finish closing on its own.
        if app.singleton
            && self
                .tracked
                .get(&app.id)
                .is_some_and(|t| t.closing_since.is_none())
        {
            return Ok(LaunchResult::AlreadyRunning);
        }
        if let Some(t) = self.tracked.get_mut(&app.id)
            && t.closing_since.is_some()
        {
            t.superseded = true;
        }
        let mut command = command(app)?;
        let (stdout, stderr) = self.log_files(&app.id);
        command.stdout(stdout).stderr(stderr).process_group(0);
        let child = spawn(&mut command, app)?;
        let pgid = child.id() as i32;
        // A non-singleton app launched twice keeps only the newest handle
        // under its id; the older instance is still reaped below because
        // its Tracked entry is moved to a unique key.
        if let Some(old) = self.tracked.remove(&app.id) {
            self.tracked.insert(format!("{}#{}", app.id, old.pgid), old);
        }
        let mut tracked = Tracked::new(Some(child), pgid);
        tracked.flatpak = app.flatpak().is_some();
        self.tracked.insert(app.id.clone(), tracked);
        self.write_record();
        Ok(LaunchResult::Started)
    }

    /// Start it once more beside the one that runs. Apps that run on without
    /// a window (in the tray) show one then, and the second start ends.
    pub fn start_again(&mut self, app: &AppEntry) -> Result<()> {
        let Some(t) = self.tracked.get_mut(&app.id) else {
            return Err(Error::msg(format!("{} is not running", app.name)));
        };
        let mut command = command(app)?;
        command.stdout(Stdio::null()).stderr(Stdio::null());
        t.again.push(spawn(command.process_group(t.pgid), app)?);
        Ok(())
    }

    /// How long ago it was started.
    pub fn age(&self, id: &str) -> Option<Duration> {
        Some(self.tracked.get(id)?.since.elapsed())
    }

    fn log_files(&self, id: &str) -> (Stdio, Stdio) {
        let Some(dir) = &self.log_dir else {
            return (Stdio::null(), Stdio::null());
        };
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::rename(
            dir.join(format!("{id}.log")),
            dir.join(format!("{id}.previous.log")),
        );
        match File::create(dir.join(format!("{id}.log"))) {
            Ok(f) => match f.try_clone() {
                Ok(f2) => (Stdio::from(f), Stdio::from(f2)),
                Err(_) => (Stdio::from(f), Stdio::null()),
            },
            Err(_) => (Stdio::null(), Stdio::null()),
        }
    }

    /// Ask an app to close. Returns false if it was not running.
    pub fn close(&mut self, id: &str) -> bool {
        let Some(t) = self.tracked.get_mut(id) else {
            return false;
        };
        if t.closing_since.is_none() {
            t.closing_since = Some(Instant::now());
            if t.flatpak {
                t.apart = programs::apart(id, t.pgid as u32);
            }
            let _ = signal_group(t.pgid, SIGTERM);
        }
        true
    }

    /// End an app at once. Returns false if it was not running.
    pub fn stop(&mut self, id: &str) -> bool {
        let Some(t) = self.tracked.get_mut(id) else {
            return false;
        };
        t.closing_since.get_or_insert_with(Instant::now);
        t.killed = true;
        if t.flatpak {
            t.apart = programs::apart(id, t.pgid as u32);
        }
        let _ = signal_group(t.pgid, SIGKILL);
        t.signal_apart(SIGKILL);
        true
    }

    /// Reap children, detect exits, escalate slow closes. Returns what
    /// changed since the last call.
    pub fn poll(&mut self) -> Vec<LifecycleEvent> {
        let mut events = Vec::new();
        let mut finished = Vec::new();
        for (key, t) in self.tracked.iter_mut() {
            if let Some(child) = t.child.as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                t.leader_status = Some(status);
                t.child = None;
            }
            t.again
                .retain_mut(|child| !matches!(child.try_wait(), Ok(Some(_))));
            let leader_gone = t.child.is_none();
            if leader_gone && !group_alive(t.pgid) {
                t.apart.retain(|p| programs::runs(*p));
                if t.apart.is_empty() {
                    finished.push(key.clone());
                    continue;
                }
                if !t.apart_asked && !t.killed {
                    t.apart_asked = true;
                    t.closing_since = Some(Instant::now());
                    t.signal_apart(SIGTERM);
                }
            }
            if let Some(since) = t.closing_since
                && !t.killed
                && since.elapsed() >= CLOSE_GRACE
            {
                let _ = signal_group(t.pgid, SIGKILL);
                t.signal_apart(SIGKILL);
                t.killed = true;
            }
        }
        for key in finished {
            let t = self.tracked.remove(&key).expect("key collected above");
            if t.superseded {
                // The app's id belongs to the instance that replaced it.
                continue;
            }
            let id = key.split('#').next().unwrap_or(&key).to_string();
            let event = if t.closing_since.is_some() {
                LifecycleEvent::Closed { id }
            } else {
                match t.leader_status {
                    Some(s) if s.success() => LifecycleEvent::Exited { id },
                    Some(s) => LifecycleEvent::Crashed {
                        id,
                        reason: describe_status(s),
                    },
                    None => LifecycleEvent::Exited { id },
                }
            };
            events.push(event);
        }
        if !events.is_empty() {
            self.write_record();
        }
        events
    }

    /// Close everything (used when the shell itself is shutting down).
    pub fn close_all(&mut self) {
        let ids: Vec<String> = self.tracked.keys().cloned().collect();
        for id in ids {
            self.close(&id);
        }
    }
}

/// How an app is started.
fn command(app: &AppEntry) -> Result<Command> {
    let argv = app.launch_argv()?;
    if crate::process::find_executable(&argv[0]).is_none() {
        return Err(Error::msg(format!("{} is not installed", app.name)));
    }
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .env("CATOSTV_APP_ID", &app.id)
        // The hand of a Wii Remote, where it is the pointer now.
        .envs(wiimote::theme::for_apps().map(|t| ("XCURSOR_THEME", t)))
        .stdin(Stdio::null());
    // A crashed app goes at once. Else its window stays, black, until all its
    // memory has been written to the disk: of a game that is gigabytes, and
    // the disk may be a stick. The crash itself is noted all the same.
    // SAFETY: two system calls on a struct of its own.
    unsafe {
        command.pre_exec(|| {
            let _ = crate::process::limit_dump(0);
            Ok(())
        });
    }
    Ok(command)
}

fn spawn(command: &mut Command, app: &AppEntry) -> Result<Child> {
    command
        .spawn()
        .map_err(|e| Error::msg(format!("{} could not start: {e}", app.name)))
}

fn describe_status(s: ExitStatus) -> String {
    match (s.code(), s.signal()) {
        (Some(c), _) => format!("exit code {c}"),
        (None, Some(sig)) => format!("signal {sig}"),
        (None, None) => "unknown status".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::AppSource;

    fn app(id: &str, command: &str) -> AppEntry {
        AppEntry {
            id: id.into(),
            name: id.into(),
            subtitle: String::new(),
            icon: "X".into(),
            accent: "violet".into(),
            command: command.into(),
            singleton: true,
            icon_path: None,
            source: Default::default(),
        }
    }

    fn poll_until(m: &mut AppManager, secs: u64) -> Vec<LifecycleEvent> {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let ev = m.poll();
            if !ev.is_empty() || Instant::now() > deadline {
                return ev;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn relaunch_keeps_the_previous_players_log() {
        let dir = crate::testutil::TempDir::new("player-logs");
        let mut manager = AppManager::new(Some(dir.path().to_path_buf()));
        manager
            .launch(&app("player", "sh -c 'echo first-playback'"))
            .unwrap();
        assert_eq!(poll_until(&mut manager, 5).len(), 1);
        manager
            .launch(&app("player", "sh -c 'echo second-playback'"))
            .unwrap();
        assert_eq!(poll_until(&mut manager, 5).len(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("player.previous.log")).unwrap(),
            "first-playback\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("player.log")).unwrap(),
            "second-playback\n"
        );
    }

    /// A Flatpak that has itself started anew by Flatpak's portal: what it is
    /// then is no child of what CatosTV has started.
    fn restarts_itself(id: &str, pid_file: &std::path::Path, more: &str) -> AppEntry {
        let wait = "while :; do sleep 60 & wait; done";
        let inner = format!("{more} echo $$ > {}; {wait}", pid_file.display());
        let command = format!("sh -c 'setsid sh -c \"$0\" & exec sleep 60' '{inner}'");
        AppEntry {
            source: AppSource::Flatpak {
                app_id: "org.test.App".into(),
            },
            ..app(id, &command)
        }
    }

    fn written(file: &std::path::Path) -> i32 {
        for _ in 0..250 {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            if let Ok(pid) = text.trim().parse() {
                return pid;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("nothing in {}", file.display());
    }

    /// (What has ended can still wait for somebody to take note of it.)
    fn runs(pid: i32) -> bool {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        stat.is_ok_and(|s| !s.contains(") Z "))
    }

    #[test]
    fn closing_a_flatpak_ends_it_where_it_has_restarted_itself() {
        let dir = crate::testutil::TempDir::new("apart");
        let file = dir.path().join("pid");
        let mut m = AppManager::new(None);
        m.launch(&restarts_itself("apart-ends", &file, "")).unwrap();
        let inner = written(&file);
        assert!(runs(inner));
        assert!(m.close("apart-ends"));
        let id = "apart-ends".to_string();
        assert_eq!(poll_until(&mut m, 4), [LifecycleEvent::Closed { id }]);
        assert!(!runs(inner));
    }

    #[test]
    fn a_flatpak_is_closing_until_all_of_it_is_gone() {
        let dir = crate::testutil::TempDir::new("apart-stays");
        let file = dir.path().join("pid");
        let mut m = AppManager::new(None);
        // It has something to save, and never gets done with it.
        let app = restarts_itself("apart-stays", &file, "trap : TERM;");
        m.launch(&app).unwrap();
        let inner = written(&file);
        assert!(m.close(&app.id));
        assert_eq!(poll_until(&mut m, 2), []);
        assert_eq!(m.state(&app.id), AppState::Closing);
        // … but not for ever.
        let id = app.id.clone();
        assert_eq!(poll_until(&mut m, 8), [LifecycleEvent::Closed { id }]);
        assert!(!runs(inner));
    }

    #[test]
    fn refuses_dangerous_process_groups() {
        assert!(signal_group(0, 0).is_err());
        assert!(signal_group(1, 0).is_err());
        assert!(signal_group(-5, 0).is_err());
    }

    #[test]
    fn clean_exit_and_crash_are_distinguished() {
        let mut m = AppManager::new(None);
        m.launch(&app("ok", "true")).unwrap();
        assert_eq!(
            poll_until(&mut m, 5),
            vec![LifecycleEvent::Exited { id: "ok".into() }]
        );
        m.launch(&app("bad", "sh -c 'exit 3'")).unwrap();
        assert_eq!(
            poll_until(&mut m, 5),
            vec![LifecycleEvent::Crashed {
                id: "bad".into(),
                reason: "exit code 3".into()
            }]
        );
        assert_eq!(m.state("bad"), AppState::NotRunning);
    }

    #[test]
    fn singleton_and_close() {
        let mut m = AppManager::new(None);
        let a = app("sleeper", "sleep 30");
        assert_eq!(m.launch(&a).unwrap(), LaunchResult::Started);
        assert_eq!(m.launch(&a).unwrap(), LaunchResult::AlreadyRunning);
        assert!(m.poll().is_empty());
        assert!(m.is_running("sleeper"));
        assert_eq!(m.running_ids(), vec!["sleeper".to_string()]);
        assert!(m.close("sleeper"));
        assert_eq!(m.state("sleeper"), AppState::Closing);
        assert_eq!(
            poll_until(&mut m, 5),
            vec![LifecycleEvent::Closed {
                id: "sleeper".into()
            }]
        );
        assert!(!m.close("sleeper"));
    }

    #[test]
    fn a_closing_app_can_be_started_again_at_once() {
        // CatosTV Home: a video picked while CatTube is open closes it and
        // starts it again with that video, right away.
        let mut m = AppManager::new(None);
        let a = app("tube", "sleep 30");
        m.launch(&a).unwrap();
        assert!(m.close("tube"));
        assert_eq!(m.launch(&a).unwrap(), LaunchResult::Started);
        assert!(m.is_running("tube"), "the new one");
        // The old one ends without a word about "tube" (the new one runs).
        std::thread::sleep(Duration::from_millis(400));
        let ev = poll_until(&mut m, 2);
        assert!(ev.is_empty(), "{ev:?}");
        assert!(m.is_running("tube"));
        assert!(m.close("tube"));
        assert_eq!(
            poll_until(&mut m, 5),
            vec![LifecycleEvent::Closed { id: "tube".into() }]
        );
    }

    #[test]
    fn an_app_without_a_window_is_started_once_more() {
        // The second start tells the first one, and ends.
        let dir = crate::testutil::TempDir::new("start-again");
        let asked = dir.path().join("asked");
        let start = format!(
            "sh -c 'if [ -e {0} ]; then echo again >> {0}; else touch {0}; exec sleep 30; fi'",
            asked.display()
        );
        let steam = app("steam", &start);
        let mut m = AppManager::new(None);
        assert!(m.start_again(&steam).is_err(), "nothing runs");
        assert_eq!(m.age("steam"), None);
        m.launch(&steam).unwrap();
        while !asked.exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        m.start_again(&steam).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while std::fs::read_to_string(&asked).unwrap() != "again\n" {
            assert!(Instant::now() < until, "it was not asked");
            std::thread::sleep(Duration::from_millis(10));
        }
        while !m.tracked["steam"].again.is_empty() {
            assert!(Instant::now() < until, "the second start is left over");
            assert!(m.poll().is_empty(), "the app itself runs on");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(m.is_running("steam") && m.age("steam").is_some());
        m.close("steam");
        let id = "steam".into();
        assert_eq!(poll_until(&mut m, 5), [LifecycleEvent::Closed { id }]);
    }

    #[test]
    fn group_outlives_launcher_process() {
        // Launcher exits immediately but leaves its real program running in
        // the same process group, like many app wrapper scripts do.
        let mut m = AppManager::new(None);
        m.launch(&app("wrapper", "sh -c 'sleep 30 & exit 0'"))
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(m.poll().is_empty());
        assert!(m.is_running("wrapper"));
        m.close("wrapper");
        assert_eq!(
            poll_until(&mut m, 5),
            vec![LifecycleEvent::Closed {
                id: "wrapper".into()
            }]
        );
    }

    #[test]
    fn stubborn_app_is_killed_after_grace_period() {
        let mut m = AppManager::new(None);
        m.launch(&app(
            "stubborn",
            "sh -c 'trap \"\" TERM; while :; do sleep 0.1; done'",
        ))
        .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        m.close("stubborn");
        let ev = poll_until(&mut m, CLOSE_GRACE.as_secs() + 5);
        assert_eq!(
            ev,
            vec![LifecycleEvent::Closed {
                id: "stubborn".into()
            }]
        );
    }

    #[test]
    fn a_stubborn_app_can_be_ended_at_once() {
        let mut m = AppManager::new(None);
        let script = "trap \"\" TERM; while :; do sleep 0.1; done";
        m.launch(&app("stubborn", &format!("sh -c '{script}'")))
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(m.stop("stubborn"));
        assert!(!m.is_running("stubborn"));
        let id = "stubborn".into();
        assert_eq!(
            poll_until(&mut m, CLOSE_GRACE.as_secs() - 2),
            [LifecycleEvent::Closed { id }]
        );
        assert!(!m.stop("stubborn"));
    }

    #[test]
    fn missing_program_is_reported() {
        let mut m = AppManager::new(None);
        let err = m.launch(&app("nope", "no-such-tv-app-xyz")).unwrap_err();
        assert_eq!(err.message(), "nope is not installed");
    }

    #[test]
    fn a_crashed_app_leaves_no_dump_of_its_memory() {
        let dir = crate::testutil::TempDir::new("no-dump");
        let mut m = AppManager::new(Some(dir.path().to_path_buf()));
        crate::process::limit_dump(u64::MAX).unwrap();
        m.launch(&app("crash", "sh -c 'ulimit -S -c; kill -ABRT $$'"))
            .unwrap();
        let events = poll_until(&mut m, 5);
        let crashed = |e: &LifecycleEvent| matches!(e, LifecycleEvent::Crashed { .. });
        assert!(events.iter().any(crashed), "{events:?}");
        let log = std::fs::read_to_string(dir.path().join("crash.log")).unwrap();
        assert_eq!(log, "0\n");
    }

    #[test]
    fn output_goes_to_log_file() {
        let dir = std::env::temp_dir().join(format!("catostv-test-logs-{}", std::process::id()));
        let mut m = AppManager::new(Some(dir.clone()));
        m.launch(&app("echo", "sh -c 'echo hello-log'")).unwrap();
        poll_until(&mut m, 5);
        let log = std::fs::read_to_string(dir.join("echo.log")).unwrap();
        assert_eq!(log.trim(), "hello-log");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_new_shell_stops_what_the_last_one_left_running() {
        let record = std::env::temp_dir().join(format!("catostv-apps-{}", std::process::id()));
        let mut m = AppManager::new(None);
        assert!(m.recover(record.clone(), None).is_empty());
        let sleeper = app("sleeper", "sleep 30");
        m.launch(&sleeper).unwrap();
        assert!(
            std::fs::read_to_string(&record)
                .unwrap()
                .ends_with(" sleeper\n")
        );
        m.launch(&app("android", "sleep 30")).unwrap();

        let mut next = AppManager::new(None);
        assert_eq!(next.recover(record.clone(), Some("android")), ["sleeper"]);
        assert!(next.is_running("android"));
        assert!(!next.is_running("sleeper"));
        assert!(next.close("android"));
        for tracked in m.tracked.values_mut() {
            tracked.child.as_mut().unwrap().wait().unwrap();
        }
        let _ = next.poll();
        assert!(!next.is_running("android"));
        assert_eq!(std::fs::read_to_string(record).unwrap(), "");
    }
}
