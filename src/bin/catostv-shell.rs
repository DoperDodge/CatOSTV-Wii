//! catostv-shell, the TV interface (workspace 1 of the appliance session).
//!
//! Responsibilities of this file: hold the app state, feed input to
//! `catostv_core::shell::Shell`, perform the `Effect`s it returns and feed
//! results back. Navigation rules live in `crates/catostv-core/src/shell.rs`,
//! drawing in `src/ui/shell.rs`.
//!
//! Threading: every system tool runs on a background job (`catostv::jobs`).
//! `App::logic` (called even while the window is hidden behind an app)
//! handles IPC, job results and app-lifecycle polling; `App::ui` handles
//! input and drawing.

use catostv::canvas::Canvas;
use catostv::hand::Hand;
use catostv::images::Images;
use catostv::performance::{Meter, Scene};
use catostv::pointer::{self, Drag, Hover, Mouse, Pointer, PutDown};
use catostv::scroll::By;
use catostv::ui::shell::{self as view, ShellView};
use catostv::{catfyn, config, jobs::Jobs, keys, theme};
use catostv_core::apps::{self, AppEntry, AppSource};
use catostv_core::audio::{self, VolumeState};
use catostv_core::bluetooth::{self, Device};
use catostv_core::catos_apps::{self, App as CatosApp};
use catostv_core::desk::{self, Place, Screen};
use catostv_core::display::{self, DisplayPrefs};
use catostv_core::fin::{self, Fin, FinEffect};
use catostv_core::first_party;
use catostv_core::flatpak::{self, InstallPhase, InstallProgress};
use catostv_core::gpu;
use catostv_core::input::{Action, InputMapper, while_opening};
use catostv_core::ipc::{self, ShellCommand};
use catostv_core::jellyfin::{self as jf, Item};
use catostv_core::key_mapper;
use catostv_core::lifecycle::{AppManager, AppState, LaunchResult, LifecycleEvent};
use catostv_core::net::{self, WifiNetwork};
use catostv_core::opening::{Seen, Start, Started, Starting, Then};
use catostv_core::playback::Source;
use catostv_core::prefs::{self, UiPrefs};
use catostv_core::process::{Cmd, Runner, SystemRunner, find_executable};
use catostv_core::programs::{self, Part};
use catostv_core::providers::website;
use catostv_core::running::{self, Running};
use catostv_core::settings::{AppView, RemoteInfo, ShellContext, SystemSnapshot};
use catostv_core::shell::services::ServiceEffect;
use catostv_core::shell::wii::{RUMBLE_MS, WiiEffect, WiiWatch};
use catostv_core::shell::{Effect, Page, Shell, StoreItem, StoreJob, Target};
use catostv_core::updates::InstallState;
use catostv_core::usage::{Sampler, Usage};
use catostv_core::wiimote::button::Button;
use catostv_core::wiimote::lend;
use catostv_core::wiimote::pairing::PairEvent;
use catostv_core::wiimote::status::{self as wii_status, Control};
use catostv_core::windows::{Act, Window};
use catostv_core::wlpointer::PAGE_STEP;
use catostv_core::x11;
use catostv_core::{
    android, cec, compositor, cursor, desktop, env, hands, idle, kdeconnect, keyboard, own_picture,
    permissions, power, remote, steam, uinput, wait,
};
use eframe::egui::{self, Rect};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How often system status is refreshed in the background.
const REFRESH_SECS: f64 = 10.0;
/// Faster refresh while something is changing (Android setup, pairing…).
const FAST_REFRESH_SECS: f64 = 2.0;
const TOAST_SECS: f64 = 2.6;
/// Time to confirm HDR after the session came back with it (the start-up
/// animation takes the first seconds).
const HDR_CONFIRM: Duration = Duration::from_secs(20);
/// Interface size is applied this long after the last change.
const SCALE_SETTLE: Duration = Duration::from_millis(700);
/// A hand that closes between two cards takes hold of the nearer one: the
/// widest space beside one (design units).
const BESIDE: f32 = 24.0;
/// A linked plex.tv account: user id, name, its token and its servers.
type PlexLinked = (String, String, String, Vec<catostv_core::plex::PlexServer>);

enum Msg {
    HiddenPinChecked(u64, Result<bool, String>),
    HiddenPinCreated(u64, Result<String, String>),
    /// KDE Connect took the name "CatosTV" (or not yet: daemon not up).
    KdeNamed(bool),
    /// Settings → Updates: a check finished.
    UpdateCheck(Result<catostv_core::updates::Check, String>),
    AppUpdateCheck(Result<Vec<flatpak::AppUpdate>, String>),
    AppUpdatesDone(Result<(), String>),
    /// A new preview for Recents: of what, the picture, and its blurred copy.
    Thumb(Place, String, String),
    /// This game can't be made larger: not to be tried again each time.
    GameStays(String),
    Usage(Usage),
    /// The app in front closed its window (it is on its way out).
    AppWindowGone(String),
    /// It has closed a window to open the next one.
    OpensAnother(String),
    /// CatosTV switched to an app: its launch screen is done.
    AppShown,
    /// Left the app in front for CatosTV (Back gesture, or the app asked);
    /// the switch is done already.
    LeftApp,
    /// A command from catostv-ctl / catostv-inputd, with when it arrived.
    Ipc(ShellCommand, Instant),
    MappedApp(String),
    /// The search for a new Wii Remote (its number) has something to say.
    WiiPair(u64, PairEvent),
    System(Box<SystemSnapshot>, Vec<AppEntry>),
    Playback(Vec<catostv_core::playback::NowPlaying>),
    PlayerGone(catostv_core::playback::Source),
    WifiScan(Result<Vec<WifiNetwork>, String>),
    WifiConnect(String, Result<(), String>),
    Volume(Result<VolumeState, String>),
    BtScan(Result<Vec<Device>, String>),
    BtPaired(String, Result<String, String>),
    DebugSsh(catostv_core::debug::SshMode, Result<(), String>),
    /// What an app may use, and why a change of that failed.
    Permissions {
        app_id: String,
        now: Result<permissions::Permissions, String>,
        failed: Option<String>,
    },
    StoreResults(Result<Vec<StoreItem>, String>),
    StoreJob(String, Option<StoreJob>),
    StoreDone(String, Result<String, String>),
    CatosAppCheck(
        Result<Vec<first_party::PackageUpdate>, String>,
        Option<(String, catos_apps::Version)>,
    ),
    CatosAppInstalled(Result<(), String>),
    Apks(Result<Vec<android::FileEntry>, String>),
    /// An Android app was launched: now switch to the app desktop.
    AndroidOpened(String),
    /// It could not be launched, and why.
    AndroidFailed(String),
    /// Android was restarted for the current display. Resume the launch.
    AndroidRetry(AndroidTask, Result<(), String>),
    /// Back on an Android app's first screen: CatosTV took over again.
    AndroidHome,
    /// The Android app CatosTV opened never came to the front.
    AndroidDidNotStart(String),
    /// Android opened no window for the app (named) in time: CatosTV stays
    /// on Home instead of showing an empty app desktop.
    AndroidNoWindow(String),
    /// Android's screen service restarted while an Android app was in
    /// front: its window shows a frozen last frame.
    AndroidScreenRestart,
    AndroidDisplayChanged(String, Vec<display::Output>),
    /// android-watch closed an Android app that hung.
    AndroidHung(String),
    /// An Android app was uninstalled: (package, name).
    AndroidRemoved(String, String),
    /// Android can't start apps any more (android-watch): restart it.
    AndroidStuck,
    /// The stuck Android session has stopped: start a fresh one.
    AndroidRestarted,
    AndroidRestartDone(Result<(), String>),
    /// Quick settings key while an app was in front.
    /// Quick settings or a volume key while an app is in front: the window
    /// has just been put on top of the app.
    OverApp(ShellCommand),
    /// New screensaver pictures on disk.
    SaverPictures(Vec<PathBuf>),
    /// New pictures for Home's background, of this kind.
    HomePictures(String, Vec<PathBuf>),
    /// The picture chosen in Files is ready to go behind Home, or not.
    OwnPicture(Result<(), String>),
    Weather(Option<catostv_core::screensaver::Weather>),
    /// Catfyn results.
    FinServers(Vec<jf::Server>),
    /// Plex servers found on this network.
    FinPlexServers(Vec<jf::Server>),
    FinLogin(Result<jf::Account, String>),
    /// Plex: a code for plex.tv/link.
    FinPlexPin(Result<String, String>),
    /// Plex: the code was entered (user id, name, plex.tv token, servers).
    FinPlexLinked(Result<PlexLinked, String>),
    FinHome(String, Result<fin::HomeData, String>),
    FinLibrary(String, Result<Vec<Item>, String>),
    FinSeasons(String, Result<Vec<Item>, String>),
    FinEpisodes(String, Result<Vec<Item>, String>),
    /// CatosTV Home's media rows (home account).
    FinHomeMedia(Vec<fin::Row>, Option<String>),
    /// A Catfyn picture (URL) is in the cache at the path (None: failed).
    FinImage(String, Option<String>),
    /// Playback ended and was reported: refresh the rows.
    /// mpv is gone; `Some` = the Up next countdown ran out, play this
    /// episode with that account.
    FinPlaybackDone(Option<Box<(jf::Account, Item)>>),
    /// A folder listing for the Files app (empty dir = fresh places).
    FilesListed(String, Result<Vec<catostv_core::files::Entry>, String>),
    /// A file operation in `dir` failed: toast, then list again.
    FilesFailed(String, String),
    /// Catfyn search results for the Search page.
    SearchMedia(String, Vec<Item>),
    /// An app started/ended (from the app watcher thread).
    /// … and whether the app has ended in the middle of its start.
    Lifecycle(LifecycleEvent, bool),
    /// An APK install finished (toast text); refresh the app list.
    ApkDone(String),
    /// An app that was just started has closed its window, and runs on.
    StillOpening(String, Instant),
    /// Android's package set changed (Play Store install/uninstall).
    AndroidAppsChanged,
    /// Appstream details for the Store page of app `id`.
    StoreDetails(String, Result<flatpak::AppDetails, String>),
    /// A Store screenshot (URL) was downloaded to the path.
    Screenshot(String, String),
    ModeFailed(String),
    Toast(String),
    Refresh,
    /// A VPN was turned on or off: a message to show (empty: none) or why
    /// it failed.
    VpnDone(Result<String, String>),
    /// VPN files found for "Add a VPN".
    VpnFiles(Vec<PathBuf>),
    Nothing,
}

/// What the app watcher thread needs to know about the UI. The shell's
/// own frames stop while its window is on the hidden desktop (Wayland sends
/// no frame callbacks there), so everything that must happen while an app
/// is in front, noticing the app exit and switching back, Recents
/// captures, runs on that thread (closing Jellyfin
/// left a black App desktop).
#[derive(Default)]
struct Watch {
    /// The app on the App desktop, or the one there before CatosTV came: the
    /// one started or brought back last, or whose window has come to the
    /// front since. A window that belongs to no app has a name of its own
    /// (`desk::stranger`).
    foreground: Option<String>,
    /// What is known about the apps' windows.
    apps: Arc<Vec<desk::App>>,
    /// The windows there are, and what was in front last, for Recents.
    open: Vec<desk::Open>,
    used: Vec<Place>,
    /// The app started last: its window may be called anything.
    starting: Starting,
    seen: Seen,
    /// Nobody has touched anything for a moment.
    quiet: bool,
    /// The hand of a Wii Remote is there. It is never quiet then.
    hand: bool,
    /// Mouse mode was on when the app was last in front (Back in the app
    /// turns it off): what the Control Center's Mouse button shows.
    mouse_live: bool,
    /// The keyboard opens as soon as this app is in front again.
    keyboard: Option<String>,
    /// Last time the shell drew a frame; old = the shell is hidden.
    last_frame: Option<Instant>,
    /// Or it has switched the display off (`ShellApp::blank_since`).
    dark: Dark,
    appliance: bool,
    key_mapper_open: bool,
    key_map: BTreeMap<u16, key_mapper::Action>,
    /// The Android app CatosTV opened last, and when: an app that
    /// never comes to the front is noticed after [`ANDROID_START_GRACE`].
    android_opened: Option<(String, Instant)>,
    primary_output: String,
    /// Draw nothing, since then: the window is about to go behind an app,
    /// and the picture it leaves there must not flash up when it next
    /// comes over the app. Ends when the window has the keys again.
    blank: Option<Instant>,
    /// When a frame was last drawn while blank (see [`wait_for_blank`]).
    blank_drawn: Option<Instant>,
    /// CatosTV's window is over the app, or about to be: the app stays as it
    /// is, as large as it is.
    over: Option<Instant>,
}

/// An idle TV whose screensaver is off: its picture is black, and a moment
/// later its display off. CatosTV is in front.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Dark {
    #[default]
    No,
    Yes,
    /// Somebody is back. CatosTV has not drawn anything since.
    Ending,
}

impl Watch {
    fn front(&self) -> Option<&desk::App> {
        let front = self.foreground.as_deref()?;
        self.apps.iter().find(|a| a.id == front)
    }

    /// An Android app is in front, or Android itself.
    fn android_front(&self) -> bool {
        self.front().is_some_and(|a| a.android)
    }

    /// Mouse mode is chosen for the app in front (`catostv_core::cursor`).
    fn mouse(&self) -> bool {
        self.front().is_some_and(|a| a.mouse)
    }

    /// CatosTV is behind an app: it draws no frames. It draws none with the
    /// display off either, but then it is in front.
    fn is_behind(&self) -> bool {
        self.dark == Dark::No && self.last_frame.is_none_or(|t| t.elapsed() > HIDDEN_AFTER)
    }

    /// It is, or is on its way there.
    fn is_hidden(&self) -> bool {
        self.is_behind() || self.blank.is_some_and(|t| t.elapsed() > BEHIND_APP_AFTER)
    }

    /// (The window comes over the app before CatosTV's loop hears of it.)
    fn is_over(&mut self, over: bool) {
        if over {
            self.over.get_or_insert_with(Instant::now);
        } else {
            self.over.take_if(|t| t.elapsed() > OVER_APP_AFTER);
        }
    }

    /// The window is about to go behind an app. (Over one it was on its way
    /// already: then it does not count as in front again for a moment.)
    fn goes_blank(&mut self, now: Instant) {
        self.blank.get_or_insert(now);
        self.blank_drawn = None;
    }

    /// The on-screen keyboard was asked for, and the app can be typed in now.
    /// `keys`: CatosTV's own window still has them.
    fn opens_keyboard(&mut self, front: uinput::Front, keys: bool) -> bool {
        // (The app may have ended meanwhile.)
        self.keyboard
            .take_if(|app| self.foreground.as_ref() != Some(app));
        front != uinput::Front::Shell && !keys && self.keyboard.take().is_some()
    }

    /// (Not of an Android app.) The first start is over with a window that
    /// stays.
    fn start_of(&self, app: &str) -> Start {
        let first = self.starting.of(app).is_some_and(Started::is_first);
        if first || !self.seen.has(app) {
            Start::First
        } else {
            Start::Usual
        }
    }

    /// The last window of this app is gone.
    fn after(&self, app: &str) -> Option<Then> {
        let its = self.starting.of(app)?;
        Some(its.last_window_gone(self.last_press(), Instant::now()))
    }

    /// So long ago somebody has pressed something, if that was just now. (Of
    /// keyboards and the like only that is known.)
    fn last_press(&self) -> Option<Duration> {
        match (self.quiet, self.hand) {
            (true, _) => None,
            (_, true) => hands::last_press().filter(|ago| *ago < JUST_NOW),
            _ => Some(Duration::ZERO),
        }
    }

    /// Somebody presses something, and the display comes on.
    fn stirs(&mut self) {
        if self.dark == Dark::Yes {
            self.dark = Dark::Ending;
        }
    }

    /// CatosTV draws again. Was it dark?
    fn is_back(&mut self) -> bool {
        let dark = std::mem::take(&mut self.dark) != Dark::No;
        if dark {
            // Its last frame is an old one, but no app was in front.
            self.last_frame = Some(Instant::now());
        }
        dark
    }
}

/// The shell repaints at least once a second while visible.
const HIDDEN_AFTER: Duration = Duration::from_millis(1500);
/// Hidden sooner right after opening an app: the switch to it comes
/// 60 ms after `Watch::blank` is set (leaving an app that was still
/// loading showed Android's home screen until the 1.5 s were over).
const BEHIND_APP_AFTER: Duration = Duration::from_millis(200);

/// This long the window may need to come over an app ([`Watch::over`]).
const OVER_APP_AFTER: Duration = Duration::from_millis(500);

/// So often the window of a game is looked at. Asking the X server takes about
/// a millisecond.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// Back from a game the display is as usual after a moment. Something is wrong
/// if it takes this long: better Home in the wrong size than none.
const ZOOM_ENDS: Duration = Duration::from_secs(1);

/// An app that has closed its window is opening another one if it runs on for
/// this long.
const REOPENS: Duration = Duration::from_secs(1);

/// A press this long ago may be what has closed a window.
const JUST_NOW: Duration = Duration::from_secs(2);

/// With nothing else to be seen, a window may take this long to make room for
/// the next one (a game that changes its resolution).
const GONE: Duration = Duration::from_millis(200);

/// A window that is still there this long after it was asked to close may be
/// asking something itself, or hang.
const STILL_THERE: Duration = Duration::from_secs(5);

/// How long an Android app may take to come to the front after CatosTV
/// opened it before Android's launcher or an older app showing instead
/// means it did not start (Android's own start timeout is 10 s).
const ANDROID_START_GRACE: Duration = Duration::from_secs(12);

/// Volume changes: the newest one's number, and one at a time.
static VOLUME_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static VOLUME_LOCK: Mutex<()> = Mutex::new(());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Poll apps (and follow Android's front app) independently of the UI loop.
/// Put Waydroid's window away while CatosTV is in front (it stayed
/// on the App desktop holding its last frame and showed through whenever
/// the compositor switched, "ghost" app screens). Opening an Android app
/// activates it again (`toplevel::activate` unminimizes).
/// Copy a file, or a folder with everything in it (symlinks skipped).
fn copy_tree(src: &std::path::Path, dest: &std::path::Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.is_dir() {
        std::fs::create_dir(dest)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dest.join(e.file_name()))?;
        }
        Ok(())
    } else if meta.is_file() {
        std::fs::copy(src, dest).map(|_| ())
    } else {
        Ok(())
    }
}

/// Leaving an Android app: nothing is done to its window. The CatosTV
/// workspace switch hides it, and any minimize would be a configure event
/// a display re-plug to Waydroid's HAL on the Android TV image, which
/// resets Android's screen and leaves a stale window behind (the
/// old minimize-on-Home was behind "Android restarted" and the duplicate
/// windows).
fn hide_android_window() {}

fn spawn_app_watcher(
    manager: Arc<Mutex<AppManager>>,
    watch: Arc<Mutex<Watch>>,
    screen: Arc<Mutex<Screen>>,
    (tx, ctx): (std::sync::mpsc::Sender<Msg>, egui::Context),
) {
    // Short: when an app closes, Android's window underneath shows until
    // this notices and CatosTV comes back.
    const TICK: Duration = Duration::from_millis(120);
    // The app in front is captured for Recents a moment after it comes to
    // the front, then now and then while it stays (each capture is a 4K
    // screenshot: every 4 s kept a core busy and the fans going).
    const THUMB_FIRST: Duration = Duration::from_secs(3);
    const THUMB_EVERY: Duration = Duration::from_secs(30);
    let run = move || {
        let mut front = None;
        // Since when the window in front is gone, with nothing after it.
        let mut gone_since: Option<Instant> = None;
        // An app that may be about to open another window, and since when.
        let mut reopens: Option<(String, Instant)> = None;
        // A new window that CatosTV has asked to be put in front.
        let mut comes: Option<u64> = None;
        let mut broken_off: Vec<String> = Vec::new();
        // What mouse mode was last set for: (front, app, chosen). It is set
        // again only when one of them changes, so Back (which turns it off
        // in catostv-inputd) holds until you leave the app.
        let mut mouse_for: Option<(uinput::Front, Option<String>, bool)> = None;
        // Whether a controller presses keys in the app in front, as last set.
        let mut pad_keys: Option<bool> = None;
        // The app a Wii Remote's profile is chosen by, as last written.
        let mut profile_app: Option<Option<String>> = None;
        let mut told_window: Option<Option<String>> = None;
        let mut told_under: Option<Option<String>> = None;
        let mut told_way_out = false;
        // What is or was written in: the keyboard goes when that changes.
        let mut writes_in: Option<(uinput::Front, Option<String>)> = None;
        // The Android app on screen has been seen in front since it was
        // opened (so Android's home screen showing afterwards means the user
        // backed out of it, not that it is still starting).
        let mut android_seen: Option<String> = None;
        // The launch record (`android-launch`) whose app has been seen in
        // front since; only then can a change of front app mean "backed
        // out".
        let mut launch_seen: Option<android::Launched> = None;
        // The app CatosTV opened last (and when), and whether it has been
        // Android's front app since.
        let mut opened_key: Option<(String, Instant)> = None;
        let mut opened_seen = false;
        let mut sf_restarts: Option<u32> = None;
        let mut hung_count: Option<u32> = None;
        let mut stuck_count: Option<u32> = None;
        let mut was_hidden = false;
        // The game in front, and when to look at its picture again.
        let mut look_again: Option<(u64, Instant)> = None;
        let mut tidy_tick = 0u8;
        let mut apps_stamp: Option<String> = None;
        let mut last_top: Option<String> = None;
        let mut last_android_display_check = None::<Instant>;
        let mut android_display_changed = false;
        let mut last_thumb: Option<Instant> = None;
        // What the captures are of, and since when it is in front.
        let mut thumb_of: Option<(Place, Instant)> = None;
        let mut generation: HashMap<Place, u32> = HashMap::new();
        // (Those of an earlier run: their windows have other numbers now.)
        let _ = std::fs::remove_dir_all(shots_dir());
        // A capture is under way (its own thread: at 4K it takes about a
        // second, and this loop must notice leaving an app meanwhile).
        let capturing = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let top_stamp = || {
            std::fs::metadata(android::TOP_PATH)
                .and_then(|m| m.modified())
                .ok()
        };
        let mut last_top_stamp = top_stamp();
        loop {
            // Android's front app changing wakes the loop early: leaving an
            // app (Back past its first screen) shows Android's own home
            // screen until CatosTV takes over, so that has to be quick. So
            // does a window that comes or goes.
            let news = lock(&screen).news();
            for _ in 0..10 {
                let fd: Vec<_> = news.iter().map(AsRawFd::as_raw_fd).collect();
                if wait::readable(&fd, Some(TICK / 10)).is_ok_and(|r| r.contains(&true)) {
                    // What belongs together comes together.
                    std::thread::sleep(TICK / 10);
                    break;
                }
                let stamp = top_stamp();
                if stamp != last_top_stamp {
                    last_top_stamp = stamp;
                    break;
                }
            }
            let (events, ended) = {
                let mut manager = lock(&manager);
                let events = manager.poll();
                let ids = events.iter().map(|e| e.id().to_string());
                let ended: Vec<_> = ids.filter(|id| !manager.is_running(id)).collect();
                (events, ended)
            };
            let (mut fg, mut android_front, appliance, mut hidden, apps, starting, mut over) = {
                let mut w = lock(&watch);
                broken_off.clear();
                for id in &ended {
                    if w.starting.ended(id, Instant::now()) {
                        broken_off.push(id.clone());
                    }
                }
                (
                    w.foreground.clone(),
                    w.android_front(),
                    w.appliance,
                    w.is_hidden(),
                    w.apps.clone(),
                    w.starting.clone(),
                    w.over.is_some(),
                )
            };
            // Every window there is, and what follows from it.
            let (all, news) = if appliance {
                let mut screen = lock(&screen);
                let all = screen.windows();
                if hidden
                    && android_front
                    && let Some(app) = &fg
                {
                    screen.desk.android(app);
                }
                let keys = |w: &Window| w.activated && w.app_id == desk::SHELL;
                let keys = all.iter().flatten().any(keys);
                let now = desk::Now {
                    // (Right after the switch it may count as hidden still.)
                    behind: hidden && !keys,
                    leaving: !hidden && !keys,
                    apps: &apps,
                    front: fg.as_deref(),
                    starting: starting.last(Instant::now()),
                    overtaken: starting.overtaken(),
                };
                let news = all.as_deref().map(|all| screen.desk.look(all, &now));
                (all, news.unwrap_or_default())
            } else {
                (None, vec![])
            };
            // (Without the lock: the X server may take its time.)
            let mut heard = Vec::new();
            if lock(&screen).desk.asks() {
                let running = x11::is_running(Path::new("/proc"));
                let all = running.then(|| x11::windows().ok()).flatten();
                heard = lock(&screen).desk.hears(all.as_deref().unwrap_or_default());
            }
            // A game shows something else after its title, and in another size.
            let now = Instant::now();
            let due = |id: u64| look_again.is_none_or(|(of, at)| of != id || now >= at);
            let game = lock(&screen).desk.watched();
            let game = game.filter(|(id, _)| due(*id) && !heard.contains(id));
            if let Some((id, window)) = game {
                if let Ok(Some(window)) = x11::window(window)
                    && let Some(name) = lock(&screen).sees(id, window)
                {
                    let _ = tx.send(Msg::GameStays(name));
                }
                heard.push(id);
            }
            // (It may have been on its way over the app while they were listed.)
            over |= lock(&watch).over.is_some();
            {
                let mut screen = lock(&screen);
                let front = all.iter().flatten().find(|w| w.activated);
                match front {
                    Some(w) if w.app_id == desk::SHELL => {
                        if !over {
                            screen.zooms(None);
                        }
                    }
                    // (It may not have its place on that yet.)
                    Some(w) if screen.zooms(Some(w.id)) && !heard.contains(&w.id) => {
                        heard.push(w.id);
                    }
                    _ => {}
                }
                // Before anybody sees it, where CatosTV goes to it.
                for id in heard {
                    let asked = screen.settle(id);
                    if front.is_some_and(|w| w.id == id) {
                        let soon = asked || screen.is_fresh();
                        let next = if soon { Duration::ZERO } else { LOOK_AGAIN };
                        look_again = Some((id, now + next));
                    }
                }
            }
            let news = lock(&screen).desk.sift(news);
            let (open, used) = {
                let desk = &lock(&screen).desk;
                (desk.open().to_vec(), desk.used().to_vec())
            };
            {
                let mut w = lock(&watch);
                w.starting.look(&open, Instant::now());
                for o in open.iter().filter(|o| !desk::is_stranger(&o.app)) {
                    if let Err(e) = w.seen.add(&o.app) {
                        eprintln!("catostv: can't remember {}: {e}", o.app);
                    }
                }
                if (&w.open, &w.used) != (&open, &used) {
                    (w.open, w.used) = (open, used);
                    ctx.request_repaint();
                }
            }
            if let Some(id) = comes {
                let window = all.iter().flatten().find(|w| w.id == id);
                // The app is on screen: no launch screen to come back to. (One
                // that was gone before it came: that screen stays.)
                if window.is_some_and(|w| w.activated || hidden) {
                    let _ = tx.send(Msg::AppShown);
                    reopens = None;
                    comes = None;
                }
                comes = comes.filter(|_| window.is_some());
            }
            let mut gone = None;
            for event in news {
                match event {
                    // A new app window while CatosTV is on screen (an app
                    // opened from here, a cast, a player): go to it. CatosTV
                    // does this, not the window manager, so it can clear its
                    // own screen first; what it shows when it goes behind an
                    // app is what flashes up when it comes back.
                    desk::Event::Opened(id) => {
                        wait_for_blank(&watch, &ctx);
                        if lock(&screen).show(id) {
                            comes = Some(id);
                        } else {
                            lock(&watch).blank = None;
                        }
                    }
                    // A game out of its launcher is in front by itself: its
                    // own choices count now, and it is what Quick settings
                    // come over and lead back to.
                    desk::Event::Front(open) => {
                        lock(&watch).foreground = Some(open.app.clone());
                        (fg, android_front) = (Some(open.app), false);
                    }
                    // The compositor may have brought up anything.
                    desk::Event::Next(id) => {
                        let mut screen = lock(&screen);
                        screen.show(id);
                        fg = screen.desk.front().map(|o| o.app.clone());
                        lock(&watch).foreground.clone_from(&fg);
                    }
                    desk::Event::Nothing { app, minimized } => gone = Some((app, minimized)),
                }
            }
            if gone.is_none() {
                gone_since = None;
            }
            let android_on_top = all.as_ref().is_some_and(|list| {
                list.iter()
                    .any(|t| t.activated && is_android_window(&t.app_id))
            });
            let recovery = compositor::android_recovery(
                android_on_top,
                lock(&watch).blank.is_none(),
                android_front,
            );
            // The requested Android window is already active. Route input
            // to it now, without waiting for the render-idle timeout.
            if android_front && android_on_top && recovery.is_none() {
                hidden = true;
            }
            if recovery == Some(compositor::AndroidRecovery::Shell) {
                eprintln!("catostv: Android covered the interface; restoring CatosTV");
                let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                let _ = catostv_core::toplevel::activate(desk::SHELL);
            } else if let Some((app, minimized)) = gone {
                // No window left: Home, not whatever else is there. (With no
                // taskbar to bring it back from, a window that is put away
                // means that, too. Opening the app again restores it.)
                let since = *gone_since.get_or_insert_with(Instant::now);
                let bare = !all.iter().flatten().any(|w| w.activated);
                if minimized || !bare || since.elapsed() >= GONE {
                    gone_since = None;
                    lock(&screen).desk.away();
                    let runs = lock(&manager).is_running(&app);
                    let then = lock(&watch).after(&app).filter(|_| runs);
                    reopens = (then == Some(Then::HomeFirst) && !minimized)
                        .then(|| (app.clone(), Instant::now()));
                    // Handled before CatosTV draws again.
                    let _ = tx.send(if minimized {
                        eprintln!("catostv: {app} minimized; back to Home");
                        Msg::LeftApp
                    } else if then == Some(Then::Picture) {
                        eprintln!("catostv: {app} closed its window to open another one");
                        Msg::OpensAnother(app)
                    } else {
                        eprintln!("catostv: {app} closed its window; back to Home");
                        Msg::AppWindowGone(app)
                    });
                    ctx.request_repaint();
                    let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                }
            } else if recovery == Some(compositor::AndroidRecovery::App) {
                // Android opened its window over the app in front (its session
                // starting, or its screen service coming back): new windows
                // come to the front, and Android's home screen covered a film
                // that went on playing. The app goes back on top; Android's
                // window is only moved behind (resizing it re-plugs Android's
                // display).
                let back = fg.as_deref().is_some_and(|app| {
                    let mut screen = lock(&screen);
                    let id = screen.desk.back_to(&known(&apps, app));
                    id.is_some_and(|id| screen.show(id))
                });
                if back {
                    eprintln!("catostv: Android came over an app; back to it");
                } else if all.is_some()
                    && fg
                        .as_deref()
                        .is_none_or(|id| !lock(&manager).is_running(id))
                    && lock(&watch).foreground == fg
                {
                    // Nothing open, or it has no window any more: Android's
                    // (it is kept running) came over Home and left its own
                    // home screen showing.
                    eprintln!("catostv: Android came over Home; back to Home");
                    if let Some(id) = fg.clone() {
                        let _ = tx.send(Msg::AppWindowGone(id));
                    }
                    ctx.request_repaint();
                    let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                }
            }
            if let Some((app, t)) = reopens.take_if(|(_, t)| t.elapsed() >= REOPENS) {
                let _ = tx.send(Msg::StillOpening(app, t));
                ctx.request_repaint();
            }
            // An app or a cast has taken the screen while the display was off,
            // and the UI loop doesn't run to notice it.
            let ours = all
                .as_ref()
                .map(|list| list.iter().any(|t| t.activated && t.app_id == desk::SHELL));
            if ours == Some(false) {
                lock(&watch).dark = Dark::No;
            }
            // What the remotes are talking to (catostv_core::uinput): Android
            // gets Android TV keys (Back = KEY_BACK).
            let now_front = match (hidden, android_front) {
                (false, _) => uinput::Front::Shell,
                (true, true) => uinput::Front::Android,
                (true, false) => uinput::Front::App,
            };
            let app = fg.clone().filter(|_| now_front != uinput::Front::Shell);
            let here = (now_front, app.clone());
            // A game has the profile of its launcher: that one can be chosen.
            let (app, window) = {
                let desk = &lock(&screen).desk;
                let window = desk.front().map(|o| o.window.app_id.clone());
                (app.map(|a| desk.home_app(&a)), window)
            };
            // A game that has the Wii Remotes keeps them under Quick settings,
            // so there is no moment without its app in one of the two places.
            let over = lock(&watch).over.is_some() && now_front == uinput::Front::Shell;
            let below = (fg.as_ref().filter(|_| over)).map(|a| lock(&screen).desk.home_app(a));
            let under_changed = appliance && told_under.as_ref() != Some(&below);
            if under_changed && below.is_some() {
                uinput::set_app_under(below.as_deref());
            }
            if appliance && profile_app.as_ref() != Some(&app) {
                uinput::set_front_app(app.as_deref());
                profile_app = Some(app);
            }
            // The game that runs in the app in front, if it is Dolphin.
            let game = running_game().filter(|g| {
                now_front == uinput::Front::App && profile_app == Some(Some(g.app.clone()))
            });
            if let Some(game) = game.as_ref().filter(|_| appliance && !told_way_out) {
                told_way_out = tell_way_out(game);
            }
            let window = window.filter(|_| now_front == uinput::Front::App);
            if appliance && told_window.as_ref() != Some(&window) {
                uinput::set_front_window(window.as_deref());
                told_window = Some(window);
            }
            if front != Some(now_front) && appliance {
                uinput::set_front(now_front);
                // Controllers go to Android only while it is in front
                // (also at start: a leftover hand-over is taken back).
                let android_changed = front.is_none()
                    || front == Some(uinput::Front::Android)
                    || now_front == uinput::Front::Android;
                if android_changed {
                    let _ = SystemRunner.run(&android::pads_cmd());
                }
                front = Some(now_front);
            }
            if under_changed {
                if below.is_none() {
                    uinput::set_app_under(None);
                }
                told_under = Some(below);
            }
            if appliance && writes_in.as_ref() != Some(&here) {
                let _ = hands::tell(&hands::News::Keyboard(Some(false)));
                writes_in = Some(here);
            }
            if appliance && lock(&watch).opens_keyboard(now_front, ours == Some(true)) {
                let _ = hands::tell(&hands::News::Keyboard(Some(true)));
            }
            if appliance && now_front == uinput::Front::App {
                lock(&watch).mouse_live = cursor::is_on();
            }
            // A controller works CatosTV's own remote apps like the remote.
            let keys = now_front == uinput::Front::App
                && fg
                    .as_deref()
                    .is_some_and(|f| catostv_core::gamepad::REMOTE_APPS.contains(&f));
            if appliance && pad_keys != Some(keys) {
                catostv_core::gamepad::set_keys(keys);
                pad_keys = Some(keys);
            }
            // (A game in Dolphin reads the controllers, its menus don't.)
            let mouse = lock(&watch).mouse() && game.is_none();
            let key = (now_front, fg.clone(), mouse);
            if appliance && mouse_for.as_ref() != Some(&key) {
                cursor::set_on(now_front == uinput::Front::App && mouse);
                mouse_for = Some(key);
            }
            // CatosTV just came to the front: Waydroid's window goes away.
            if appliance && was_hidden && !hidden {
                hide_android_window();
            }
            was_hidden = hidden;
            // An Android app in front: Waydroid's full-screen window (every
            // Android app shows in it) is kept in front; it is never
            // minimized or closed.
            tidy_tick = (tidy_tick + 1) % 4;
            if appliance && hidden && android_front && tidy_tick == 0 {
                // A mode change or a restored window can lose its fullscreen
                // state. Reassert it once, without minimizing or toggling it.
                let small =
                    |w: &&Window| w.activated && is_android_window(&w.app_id) && !w.fullscreen;
                if let Some(w) = all.iter().flatten().find(small) {
                    lock(&screen).act(w.id, Act::Fullscreen(true));
                }
                // Only when Android's front app changes (every
                // window touch is a re-plug), and only a raise.
                let top = android::read_top().filter(|t| !android::is_android_home(t));
                if top != last_top {
                    if let Some(t) = &top {
                        let _ = catostv_core::toplevel::raise_if_needed(&android::window_of(t));
                    }
                    last_top = top;
                }
            }
            if appliance
                && hidden
                && android_front
                && android_on_top
                && last_android_display_check.is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
            {
                last_android_display_check = Some(Instant::now());
                let primary = lock(&watch).primary_output.clone();
                let changed = std::fs::read_to_string(
                    catostv_core::env::runtime_dir().join(android::SESSION_OUTPUTS),
                )
                .ok()
                .and_then(|start| {
                    let outputs = display::outputs(&mut SystemRunner).ok()?;
                    android::session_display_changed(&start, &outputs, &primary).then_some(outputs)
                });
                let size_changed = changed.is_some();
                // Ignore a single transient configuration during HDMI reconnect.
                if android_display_changed
                    && let Some(outputs) = changed
                    && let Some(package) =
                        android::read_top().filter(|p| !android::is_android_home(p))
                    && compositor::show_shell_workspace(&mut SystemRunner, true).is_ok()
                {
                    let _ = tx.send(Msg::AndroidDisplayChanged(package, outputs));
                    ctx.request_repaint();
                    android_display_changed = false;
                    continue;
                }
                android_display_changed = size_changed;
            } else if !android_front || !android_on_top {
                android_display_changed = false;
            }
            // Something installed or removed inside Android (Play Store):
            // the app list is re-read.
            if appliance && tidy_tick == 2 {
                let stamp = android::read_apps_stamp();
                if stamp != apps_stamp {
                    // The first fingerprint after a boot counts too: it is
                    // the moment Android can list its apps, and the icons
                    // are made from that list.
                    if stamp.is_some() {
                        let _ = tx.send(Msg::AndroidAppsChanged);
                        ctx.request_repaint();
                    }
                    apps_stamp = stamp;
                }
            }
            // Android's screen service died (its window keeps the last
            // frame): back to CatosTV, which tells the user.
            if let Some((_, restarts)) = android::read_sf() {
                // Whether or not the shell already counts as hidden: the
                // crash can come within a second of the launch.
                if sf_restarts.is_some_and(|r| restarts > r) && appliance && android_front {
                    let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                    hide_android_window();
                    let _ = tx.send(Msg::AndroidScreenRestart);
                    ctx.request_repaint();
                }
                sf_restarts = Some(restarts);
            }
            // Android stopped being able to start apps (android-watch).
            if let Some(count) = android::read_stuck() {
                if stuck_count.is_some_and(|c| count > c) && appliance {
                    let _ = tx.send(Msg::AndroidStuck);
                    ctx.request_repaint();
                }
                stuck_count = Some(count);
            } else {
                stuck_count = Some(0);
            }
            // An Android app hung and android-watch closed it.
            if let Some((count, pkg)) = android::read_hung() {
                if hung_count.is_some_and(|c| count > c) && appliance {
                    let _ = tx.send(Msg::AndroidHung(pkg));
                    ctx.request_repaint();
                }
                hung_count = Some(count);
            } else {
                hung_count = Some(0);
            }
            // Back on an Android app's first screen shows Android's own home
            // screen: come back to CatosTV instead, like any other app.
            // In full-screen mode Back past the app's first screen shows
            // Android's previous task instead: an app that was
            // running before CatosTV opened this one means the user backed
            // out too, unless the app itself brought it forward.
            //
            // The app CatosTV opened coming to the front counts from the
            // start, before CatosTV counts as hidden: leaving an app that was
            // still loading goes Home too, not after the start time is over.
            let opened = lock(&watch).android_opened.clone();
            if opened_key != opened {
                opened_seen = false;
                opened_key = opened.clone();
            }
            if appliance
                && android_front
                && !opened_seen
                && let Some((p, _)) = &opened
                && android::top_for_launch(p).as_deref() == Some(p.as_str())
            {
                opened_seen = true;
            }
            if appliance && hidden && android_front {
                let launched = android::read_launched();
                if launch_seen.as_ref() != launched.as_ref() {
                    launch_seen = None;
                }
                let grace_over = opened
                    .as_ref()
                    .is_none_or(|(_, at)| at.elapsed() > ANDROID_START_GRACE);
                let opened_pkg = opened.map(|(p, _)| p);
                // `Some(None)`: back Home; `Some(Some(pkg))`: back Home, the
                // app CatosTV opened never came up.
                let mut go_home: Option<Option<String>> = None;
                match android::read_top() {
                    // Android's launcher: the app was left (Back past its
                    // first screen), died, or never started, always back
                    // to CatosTV. Right after opening, only once the
                    // app has shown or its start time is over.
                    Some(top) if android::is_android_home(&top) => {
                        if opened_seen || (opened_pkg.is_none() && android_seen.is_some()) {
                            go_home = Some(None);
                        } else if grace_over {
                            go_home = Some(opened_pkg.clone());
                        }
                    }
                    Some(top) => {
                        if opened_pkg.as_deref() == Some(top.as_str()) {
                            opened_seen = true;
                        }
                        if launched.as_ref().is_some_and(|l| l.package == top) {
                            launch_seen = launched.clone();
                            android_seen = Some(top);
                        } else if let Some(l) = &launch_seen
                            && android::backed_out(&top, l, &android::read_tasks())
                        {
                            go_home = Some(None);
                        } else if !opened_seen
                            && grace_over
                            && opened_pkg.as_deref().is_some_and(|p| p != top)
                            && launched.as_ref().is_some_and(|l| l.before.contains(&top))
                        {
                            // The opened app never came up and Android fell
                            // back to an app that was running before
                            // ("SmartTube opened YouTube").
                            go_home = Some(opened_pkg.clone());
                        } else {
                            android_seen = Some(top);
                        }
                    }
                    None => {}
                }
                if let Some(failed) = go_home {
                    launch_seen = None;
                    android_seen = None;
                    lock(&watch).android_opened = None;
                    let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                    hide_android_window();
                    let _ = tx.send(match failed {
                        Some(pkg) => Msg::AndroidDidNotStart(pkg),
                        None => Msg::AndroidHome,
                    });
                    ctx.request_repaint();
                }
            } else {
                android_seen = None;
                launch_seen = None;
            }
            if !events.is_empty() {
                let front_ended = events.iter().any(|ev| {
                    fg.as_deref() == Some(ev.id())
                        || (android_front && ev.id() == android::SESSION_APP_ID)
                });
                // On a dark TV CatosTV is in front already, and switching to it
                // would light the display (`compositor::show_shell_after_cast`).
                if front_ended && appliance && lock(&watch).dark != Dark::Yes {
                    // Back to CatosTV right away; the UI catches up (and
                    // handles the event) once it is visible again.
                    let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                    hide_android_window();
                }
                for ev in events {
                    let early = broken_off.iter().any(|id| id == ev.id());
                    if tx.send(Msg::Lifecycle(ev, early)).is_err() {
                        return;
                    }
                }
                ctx.request_repaint();
                continue;
            }
            // Recents preview of the window in front: a small
            // screenshot every few seconds while CatosTV itself is hidden
            // (so a capture never shows CatosTV), plus a blurred copy for
            // the Recents backdrop. Android apps are named by the package
            // Android shows, so each Android app gets its own preview.
            let place = if android_front {
                android::read_top()
                    .filter(|t| !android::is_android_home(t))
                    .map(|t| format!("android-{}", catostv_core::apps::slug(&t)))
                    .filter(|id| !known(&apps, id).hidden)
                    .map(Place::App)
            } else {
                lock(&screen).desk.front_card(&apps)
            };
            let Some(place) = place else { continue };
            if !hidden {
                thumb_of = None;
            } else if thumb_of.as_ref().is_none_or(|(of, _)| *of != place) {
                // Something else in front: its first capture comes soon.
                thumb_of = Some((place.clone(), Instant::now()));
                last_thumb = None;
            }
            let settled = thumb_of
                .as_ref()
                .is_some_and(|(_, since)| since.elapsed() >= THUMB_FIRST);
            if !appliance
                || !hidden
                || !settled
                || last_thumb.is_some_and(|t| t.elapsed() < THUMB_EVERY)
                || capturing.load(std::sync::atomic::Ordering::Acquire)
            {
                continue;
            }
            last_thumb = Some(Instant::now());
            let _ = std::fs::create_dir_all(shots_dir());
            let g = generation.entry(place.clone()).or_insert(0);
            *g = g.wrapping_add(1);
            let [shot, blur] = shots(&place, *g % 2);
            let cmd = Cmd::new("grim")
                .args(["-s", "0.25", "-l", "1", "-t", "png", &shot])
                .timeout(Duration::from_secs(5));
            capturing.store(true, std::sync::atomic::Ordering::Release);
            let (tx, ctx, capturing) = (tx.clone(), ctx.clone(), capturing.clone());
            std::thread::spawn(move || {
                if SystemRunner.run(&cmd).is_ok_and(|o| o.success())
                    && catostv::images::blurred_copy(&shot, &blur)
                {
                    let _ = tx.send(Msg::Thumb(place, shot, blur));
                    ctx.request_repaint();
                }
                capturing.store(false, std::sync::atomic::Ordering::Release);
            });
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("catostv-apps".into())
        .spawn(run)
    {
        eprintln!("catostv-shell: could not start the app watcher: {e}");
    }
}

/// The previews for Recents.
fn shots_dir() -> PathBuf {
    catostv_core::env::runtime_dir().join("catostv-recents")
}

/// The two pictures of one of them. (A new one never overwrites the one that
/// is on screen: they take turns.)
fn shots(place: &Place, turn: u32) -> [String; 2] {
    let name = match place {
        Place::Window(id) => format!("window-{id}"),
        Place::App(id) => id.clone(),
    };
    ["", "-blur"].map(|kind| {
        let file = shots_dir().join(format!("{name}-{turn}{kind}.png"));
        file.to_string_lossy().into_owned()
    })
}

/// The first key, click or movement lights a dark display. swayidle does that
/// too, but not while something plays on behind CatosTV (`idle`).
fn light_when_somebody_is_back(watch: Arc<Mutex<Watch>>, light_up: impl Fn() + Send + 'static) {
    let run = move || -> catostv_core::Result<()> {
        let mut input = idle::Input::connect()?;
        loop {
            let somebody = input.wait_for_change()?;
            lock(&watch).quiet = !somebody;
            if somebody {
                lock(&watch).stirs();
                light_up();
            }
        }
    };
    let started = std::thread::Builder::new()
        .name("catostv-input".into())
        .spawn(move || {
            let Err(e) = run() else { return };
            eprintln!("catostv-shell: {e}");
        });
    if let Err(e) = started {
        eprintln!("catostv-shell: could not wait for input: {e}");
    }
}

/// Something to do once the Android session is up.
#[derive(Clone)]
enum AndroidTask {
    Launch(String),
    /// Google Play's page of an app.
    StorePage(String),
    InstallApk(String),
    OpenAurora,
    /// Put Aurora Store on Home after setup (no launch).
    InstallAurora,
}

struct ShellApp {
    hidden_apps: Vec<AppEntry>,
    pin_attempts: catostv::hidden_pin::Attempts,
    /// KDE Connect announces "CatosTV" (set once the daemon answers).
    kde_named: bool,
    /// When the last update was asked for: an older state isn't about it.
    update_asked: Option<std::time::SystemTime>,
    updates_checked_at: Option<Instant>,
    catos_apps_checked_at: Option<Instant>,
    update_notice: String,
    /// Recents previews: (capture, blurred copy).
    thumbs: HashMap<Place, (String, String)>,
    /// What is open. What it uses is measured while it is to be seen.
    running: Running,
    sampler: Arc<Mutex<Sampler>>,
    /// The performance display, while it is on.
    meter: Option<Meter>,
    usage_at: Option<Instant>,
    /// Windows that were asked to close.
    asked: Vec<(u64, Instant)>,
    shell: Shell,
    mapper: InputMapper,
    pointer: Pointer,
    hits: Vec<(Rect, Target)>,
    hover: Hover<Target>,
    /// Where the pointer was last seen.
    pointer_at: Option<egui::Pos2>,
    /// The Wii Remote's, which catostv-overlay draws.
    hand: Hand,
    /// A page that is taken along with it, or the slider it holds.
    drag: Drag,
    /// What moved the selection last.
    by: By,
    slider: Option<Target>,
    /// A design unit in points, as drawn last.
    unit: f32,
    /// Under the hand when A went down on the test page.
    hand_pressed: Option<Target>,
    configured: Vec<AppEntry>,
    discovered: Vec<AppEntry>,
    apps: Vec<AppEntry>,
    installed: Vec<bool>,
    /// Shared with the app watcher thread, which polls it.
    manager: Arc<Mutex<AppManager>>,
    watch: Arc<Mutex<Watch>>,
    screen: Arc<Mutex<Screen>>,
    /// The display is drawn as large as a game needs it, and since when this
    /// window waits for the end of that.
    zoomed: Arc<std::sync::atomic::AtomicBool>,
    zoom_ends: Option<Instant>,
    /// When it was last seen like that.
    zoomed_at: Option<Instant>,
    sys: SystemSnapshot,
    prefs: UiPrefs,
    display: DisplayPrefs,
    images: Images,
    store_icons: HashMap<String, String>,
    jobs: Jobs<Msg>,
    /// Toast text and wall-clock expiry. Wall-clock (not egui time) because
    /// egui's clock is frozen while the shell is hidden behind an app.
    toast: Option<(String, Instant)>,
    last_refresh: Option<Instant>,
    refreshing: bool,
    playback_at: Option<Instant>,
    playback_reading: bool,
    pending_restart: HashSet<String>,
    /// Websites taken off this TV while Firefox was still closing: its app
    /// id → the service. The profile goes when Firefox is gone.
    pending_forget: HashMap<String, String>,
    /// The Waydroid session was started by this shell instance (once, at
    /// start-up or right after setup) so Android apps open without delay.
    android_started: bool,
    /// Home commands to finish before an app is brought forward again.
    android_home: Vec<android::HomeRequest>,
    /// Android apps launched since the session started (shown as running,
    /// closable from Recents). Cleared when the Android session ends.
    android_running: Vec<String>,
    /// Store screenshots: URL → cached PNG.
    store_shots: HashMap<String, String>,
    /// The app being opened (launch bounce on its tile) and since when.
    launching: Option<(String, Instant)>,
    /// What kind of start that is: what its picture says, and for how long.
    launch_start: Start,
    /// What Steam's updater is doing meanwhile, and when that was looked up.
    steam_step: Option<(Option<steam::Step>, Instant)>,
    /// The splash of a launch that just ended, fading out.
    launch_end: Option<(String, Instant)>,
    /// Android was last started again after its session ended.
    android_kept_at: Option<Instant>,
    /// When the shell started (start-up animation).
    started: Instant,
    /// Notices waking from Sleep (keys right after are ignored).
    wake: power::WakeGuard,
    /// Catfyn accounts and the Home "Continue watching" row.
    media: fin::Media,
    /// Catfyn pictures: URL → cached PNG (None = failed, do not retry).
    fin_images: HashMap<String, Option<String>>,
    /// Bumped to stop waiting for a plex.tv/link code.
    plex_wait: Arc<std::sync::atomic::AtomicU64>,
    /// Pictures the last frame wanted but did not have.
    fin_wanted: RefCell<Vec<String>>,
    fin_fetching: HashSet<String>,
    last_media_refresh: Option<Instant>,
    /// When the current page was opened (page transition animation).
    page_since: Instant,
    last_page: Page,
    confirm_deadline: Option<Instant>,
    key_capture: key_mapper::CaptureLease,
    key_capture_deadline: Option<Instant>,
    /// Controller navigation waiting for the next frame.
    pending_nav: Vec<catostv_core::input::Action>,
    /// The Wii Remotes' service.
    wii: catostv::wii::Link,
    /// Last time the shell asked to be full screen again, how many times
    /// in a row, and the screen size it last saw.
    refit_at: Option<Instant>,
    refits: u32,
    refit_screen: Option<egui::Vec2>,
    /// Interface size waiting to be applied: (output, scale, when).
    pending_scale: Option<(String, f32, Instant)>,
    pending_video_output: bool,
    first_snapshot: bool,
    was_focused: bool,
    /// Quick settings or the volume panel is on top of an app (the window
    /// is on the App desktop and draws only that), with the page and
    /// whether Catfyn or Files was open when it came: when it closes on
    /// a different screen, CatosTV comes to the front instead of the app.
    over_app: Option<(Page, bool)>,
    /// Since when it is over the app without the keys (they would reach
    /// the app: OK paused Catfyn's player once).
    over_app_unfocused: Option<Instant>,
    /// Last Wi-Fi search for Settings → Network.
    wifi_scanned: Option<Instant>,
    /// What closes it goes to CatosTV, not back to the app.
    leave_to_shell: bool,
    /// Leave after the sheet fades and two clear frames have been drawn.
    leaving: Option<(bool, u8, Instant)>,
    /// The volume panel closes then, and since when it shows.
    volume_until: Option<Instant>,
    volume_since: Instant,
    /// The screensaver while it shows, the last weather and when it came,
    /// and the last key, click or app change (for the idle start).
    saver: Option<catostv::saver::Slideshow>,
    /// What started it, if somebody did.
    put_down: PutDown,
    mouse: Mouse,
    /// Pictures behind the interface, and which kind (Settings →
    /// Customization → Home background).
    home_bg: Option<(String, catostv::saver::Slideshow)>,
    home_bg_fetching: bool,
    weather: Option<(catostv_core::screensaver::Weather, Instant)>,
    saver_fetching: bool,
    last_input: Instant,
    /// A key or a click in CatosTV, no mere movement.
    last_press: Instant,
    /// Since when the screen is black (the display itself goes off two
    /// seconds later, see `display::PowerSwitch`), and the switch.
    blank_since: Option<Instant>,
    power: display::PowerSwitch,
    appliance: bool,
    home: PathBuf,
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home/catostv"))
}

/// True if a process with this exact name (`/proc/<pid>/comm`) is running.
/// Whether a process called `name` runs. The kernel keeps only the first
/// 15 characters of a process name (`catostv-wlfilter` shows as
/// `catostv-wlfilte`), so compare those.
fn process_running(name: &str) -> bool {
    let name: String = name.chars().take(15).collect();
    std::fs::read_dir("/proc")
        .map(|d| {
            d.flatten().any(|e| {
                std::fs::read_to_string(e.path().join("comm"))
                    .map(|c| c.trim() == name)
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn snapshot(appliance: bool, home: &Path) -> (SystemSnapshot, Vec<AppEntry>) {
    let mut r = SystemRunner;
    let bt = bluetooth::status(&mut r);
    let has = |p: &str| find_executable(p).is_some();
    let flatpak_available = has("flatpak");
    let android = if has("waydroid") {
        android::status(&mut r)
    } else {
        android::AndroidStatus::default()
    };
    let remote = remote::read_pin().map(|pin| RemoteInfo {
        url: remote::local_ipv4()
            .map(remote::url_hint)
            .unwrap_or_else(|| format!("port {}", remote::PORT)),
        pin,
    });
    let bt_devices = if bt.available {
        bluetooth::known_devices(&mut r)
    } else {
        Vec::new()
    };
    let bt_details = bt_devices
        .iter()
        .map(|d| {
            bluetooth::info(&mut r, &d.address).unwrap_or_else(|_| bluetooth::DeviceInfo {
                address: d.address.clone(),
                name: d.name.clone(),
                paired: true,
                ..Default::default()
            })
        })
        .collect();
    let audio_cards = audio::cards(&mut r).unwrap_or_default();
    let kb_environment =
        std::fs::read_to_string(keyboard::environment_path(home)).unwrap_or_default();
    let sys = SystemSnapshot {
        hidden_apps: Vec::new(),
        wifi_on: net::wifi_state(&mut r).ok().flatten(),
        net: net::status(&mut r).ok(),
        vpns: catostv_core::vpn::list(&mut r).unwrap_or_default(),
        bluetooth: bt,
        bt_devices,
        bt_details,
        volume: audio::get(&mut r).ok(),
        appliance,
        outputs: if has("wlr-randr") {
            display::outputs(&mut r).unwrap_or_default()
        } else {
            Vec::new()
        },
        weak_graphics: gpu::draws_weakly(Path::new("/sys/class/drm")),
        sinks: audio::outputs(&mut r, &audio_cards).unwrap_or_default(),
        hdmi_hint: audio::hdmi_profile_hint(&audio_cards),
        hdmi_profiles: audio::hdmi_candidates(&audio_cards),
        keyboard_layout: keyboard::layout_from_environment(&kb_environment).into(),
        android,
        android_setup: android::read_setup_state(),
        android_repairing: android::repair_running(&mut r),
        android_restarting: false,
        gsf_id: android::read_gsf_id(),
        android_download: android::read_download_progress(),
        android_image: android::installed_image(),
        flatpaks: if flatpak_available {
            flatpak::installed(&mut r).unwrap_or_default()
        } else {
            Vec::new()
        },
        flatpak_available,
        remote,
        kde: if process_running("kdeconnectd") {
            kdeconnect::devices(&mut r).unwrap_or_default()
        } else {
            Vec::new()
        },
        cast_running: process_running("catostv-castd"),
        ip_address: remote::local_ipv4().map(|ip| ip.to_string()),
        storage: catostv_core::sysinfo::storage(&mut r),
        ethernet: net::ethernet(&mut r),
        updates: catostv_core::settings::UpdatesView {
            install: catostv_core::updates::read_state(),
            versions: catostv_core::updates::read_versions(),
            ..Default::default()
        },
        debug: catostv_core::debug::status(process_running("catostv-wlfilter")),
        controllers: catostv_core::evdev::scan_devices(
            Path::new("/dev/input"),
            Path::new("/sys/class/input"),
        )
        .into_iter()
        .filter(|d| d.gamepad && !is_wii_part(&d.name))
        .map(|d| d.name)
        .collect(),
        // Kept up to date by `catostv::wii::Link`.
        wii: Default::default(),
        service_tests: catostv_core::providers::record::load(home).0,
    };
    let mut discovered = catos_apps::discover(home);
    discovered.extend(desktop::discover(home));
    (sys, discovered)
}

/// A Wii Remote has its own page: neither its parts nor the game controller
/// it plays is one to set up under Navigation & controllers.
fn is_wii_part(name: &str) -> bool {
    name == cursor::WII_PAD_NAME || catostv_core::wiimote::device::Node::of(name).is_some()
}

/// Run a flatpak transaction, streaming progress to the shell.
fn run_store_job(tx: std::sync::mpsc::Sender<Msg>, ctx: egui::Context, id: String, remove: bool) {
    let send = |m: Msg| {
        let _ = tx.send(m);
        ctx.request_repaint();
    };
    let mut r = SystemRunner;
    if !remove && let Err(e) = flatpak::ensure_flathub_user(&mut r) {
        return send(Msg::StoreDone(id, Err(e.to_string())));
    }
    let cmd = if remove {
        flatpak::uninstall_cmd(&id)
    } else {
        flatpak::install_progress_cmd(&id)
    };
    let cmd = match cmd {
        Ok(c) => c,
        Err(e) => return send(Msg::StoreDone(id, Err(e.to_string()))),
    };
    let child = std::process::Command::new(&cmd.program)
        .args(&cmd.args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return send(Msg::StoreDone(id, Err(format!("flatpak: {e}")))),
    };
    // stderr is drained on its own thread so a full pipe never blocks.
    let mut stderr = child.stderr.take();
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let mut progress = InstallProgress::new();
    let mut buf = [0u8; 4096];
    let mut line = Vec::new();
    let mut last_sent = Instant::now();
    if let Some(mut out) = child.stdout.take() {
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            for &b in &buf[..n] {
                if b == b'\n' || b == b'\r' {
                    progress.feed(&String::from_utf8_lossy(&line));
                    line.clear();
                } else {
                    line.push(b);
                }
            }
            if !remove && last_sent.elapsed() > Duration::from_millis(300) {
                last_sent = Instant::now();
                send(Msg::StoreJob(
                    id.clone(),
                    Some(StoreJob::Installing(progress.fraction())),
                ));
            }
        }
    }
    progress.feed(&String::from_utf8_lossy(&line));
    let status = child.wait();
    let stderr = err_thread.join().unwrap_or_default();
    for l in stderr.lines() {
        progress.feed(l);
    }
    let ok = status.map(|s| s.success()).unwrap_or(false);
    let result = match (&progress.phase, ok) {
        (InstallPhase::Failed(e), _) => Err(e.clone()),
        (_, true) => Ok(id.clone()),
        (_, false) => Err(stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("flatpak failed")
            .trim()
            .to_string()),
    };
    send(Msg::StoreDone(id, result));
}

impl ShellApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let appliance = env::is_appliance();
        let android_config = Path::new(android::SESSION_CONFIG);
        let keep_android = appliance
            && android::is_booted()
            && android_config.is_file()
            && !android::session_is_stale(android_config);
        if appliance && let Err(e) = catostv_core::files::set_up_folders(&env::home()) {
            eprintln!("catostv-shell: the folders for downloads and so on: {e}");
        }
        let mut manager = AppManager::new(Some(env::state_dir().join("apps")));
        let left = manager.recover(
            catostv_core::lifecycle::record_path(),
            keep_android.then_some(android::SESSION_APP_ID),
        );
        if !left.is_empty() {
            eprintln!(
                "catostv: stopped apps the last interface left running: {}",
                left.join(", ")
            );
        }
        theme::setup(&cc.egui_ctx);
        let mut prefs = prefs::load();
        catostv::i18n::apply(&prefs.lang);
        // HDR lasts until the next reboot only (runtime flag).
        prefs.hdr = prefs::hdr_flag_path().exists();
        theme::set_accent(&prefs.accent);
        theme::set_theme(prefs.theme);
        let jobs = Jobs::new(&cc.egui_ctx);
        let mut screen = Screen::default();
        screen.desk.choose(&prefs.larger_apps);
        let mut app = Self {
            hidden_apps: Vec::new(),
            pin_attempts: Default::default(),
            shell: Shell::speaking(catostv::i18n::tr),
            update_asked: None,
            updates_checked_at: None,
            catos_apps_checked_at: None,
            update_notice: String::new(),
            kde_named: false,
            thumbs: HashMap::new(),
            running: Running::default(),
            sampler: Default::default(),
            meter: None,
            usage_at: None,
            asked: Vec::new(),
            mapper: InputMapper::new(),
            pointer: Pointer::new(),
            hits: Vec::new(),
            hover: Hover::default(),
            pointer_at: None,
            hand: Hand::default(),
            drag: Drag::default(),
            by: By::default(),
            slider: None,
            unit: 1.0,
            hand_pressed: None,
            configured: Vec::new(),
            discovered: Vec::new(),
            apps: Vec::new(),
            installed: Vec::new(),
            manager: Arc::new(Mutex::new(manager)),
            zoomed: screen.zoom.flag(),
            zoom_ends: None,
            zoomed_at: None,
            screen: Arc::new(Mutex::new(screen)),
            watch: Arc::new(Mutex::new(Watch {
                appliance,
                seen: Seen::load(env::state_dir().join("seen-apps")),
                ..Watch::default()
            })),
            sys: SystemSnapshot {
                appliance,
                wii: catostv::wii::read(),
                ..SystemSnapshot::default()
            },
            prefs,
            display: display::load_prefs(),
            images: Images::new(),
            store_icons: HashMap::new(),
            jobs,
            toast: None,
            last_refresh: None,
            refreshing: false,
            playback_at: None,
            playback_reading: false,
            pending_restart: HashSet::new(),
            pending_forget: HashMap::new(),
            android_started: false,
            android_home: Vec::new(),
            android_running: Vec::new(),
            store_shots: HashMap::new(),
            launching: None,
            launch_start: Start::default(),
            steam_step: None,
            launch_end: None,
            android_kept_at: None,
            started: Instant::now(),
            wake: power::WakeGuard::default(),
            media: fin::Media {
                accounts: {
                    let a = jf::load_accounts(&home_dir());
                    catfyn::remember_accounts(&a);
                    a
                },
                home: Vec::new(),
                home_note: None,
                now_playing: Vec::new(),
            },
            fin_images: HashMap::new(),
            plex_wait: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            fin_wanted: RefCell::new(Vec::new()),
            fin_fetching: HashSet::new(),
            last_media_refresh: None,
            page_since: Instant::now(),
            last_page: Page::Home,
            confirm_deadline: None,
            key_capture: key_mapper::CaptureLease::default(),
            key_capture_deadline: None,
            pending_scale: None,
            pending_video_output: false,
            pending_nav: Vec::new(),
            wii: Default::default(),
            refit_at: None,
            refits: 0,
            refit_screen: None,
            first_snapshot: true,
            was_focused: true,
            over_app: None,
            over_app_unfocused: None,
            wifi_scanned: None,
            leave_to_shell: false,
            leaving: None,
            volume_until: None,
            volume_since: Instant::now(),
            saver: None,
            put_down: PutDown::default(),
            mouse: Mouse::default(),
            weather: None,
            saver_fetching: false,
            home_bg: None,
            home_bg_fetching: false,
            last_input: Instant::now(),
            last_press: Instant::now(),
            blank_since: None,
            power: display::PowerSwitch::start(appliance),
            appliance,
            home: home_dir(),
        };
        let (tx, ctx) = app.jobs.sender();
        let watch = app.watch.clone();
        app.empty_website_trash();
        let _ = key_mapper::set_capture(false);
        let config = compositor::config_path(&app.home);
        if config.is_file() || !app.prefs.key_map.is_empty() {
            match key_mapper::apply(&mut SystemRunner, &config, &app.prefs.key_map) {
                Ok(()) => lock(&watch).key_map = app.prefs.key_map.clone(),
                Err(e) => {
                    eprintln!("catostv-shell: could not load remote key mappings: {e}");
                    if !app.prefs.key_map.is_empty() {
                        app.show_toast(&cc.egui_ctx, "Could not load remote key mappings");
                    }
                }
            }
        }
        let key_sender = Mutex::new(uinput::KeySender::new(cursor::MAPPED_KEYS_NAME));
        let light_up = app.power.waker();
        let mute_key = Mutex::new(audio::MuteKey::default());
        if let Err(e) = ipc::spawn_listener(ipc::socket_path(), move |cmd| {
            // With the display off nothing is drawn and the UI loop rests: it
            // would hear of this only once something else had lit the display.
            if cmd.wakes() {
                lock(&watch).stirs();
                light_up();
            }
            // A button of the Wii Remote opens an app, as a mapped key does.
            if cmd == ShellCommand::WiiLaunch {
                let Some(id) = wii_status::asked_app() else {
                    return;
                };
                let (appliance, hidden) = {
                    let w = lock(&watch);
                    (w.appliance, w.is_hidden())
                };
                let _ = tx.send(Msg::MappedApp(id));
                ctx.request_repaint();
                if appliance && hidden {
                    let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                }
                return;
            }
            let cmd = if let ShellCommand::MappedKey(code) = cmd {
                let (action, appliance, hidden) = {
                    let w = lock(&watch);
                    if w.key_mapper_open {
                        return;
                    }
                    (w.key_map.get(&code).cloned(), w.appliance, w.is_hidden())
                };
                match action {
                    None => return,
                    Some(key_mapper::Action::Quick) => ShellCommand::Quick,
                    Some(key_mapper::Action::Home) if appliance => {
                        // Let the stock Home shortcut move and focus the shell
                        // window, including when Control Center is over an app.
                        let _ =
                            SystemRunner.run_ok(&Cmd::new("wtype").args(["-k", "XF86HomePage"]));
                        return;
                    }
                    Some(key_mapper::Action::Home) => ShellCommand::Home,
                    Some(key_mapper::Action::Back) if appliance && hidden => {
                        // KeySender translates Escape to KEY_BACK for Android.
                        let _ = lock(&key_sender).tap("Escape");
                        return;
                    }
                    Some(key_mapper::Action::Back) => ShellCommand::NavBack,
                    Some(key_mapper::Action::VolumeUp) => ShellCommand::VolumeUp,
                    Some(key_mapper::Action::VolumeDown) => ShellCommand::VolumeDown,
                    Some(key_mapper::Action::Mute) => ShellCommand::Mute,
                    Some(key_mapper::Action::PowerMenu) => {
                        if appliance {
                            let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                        }
                        ShellCommand::Power
                    }
                    Some(
                        action @ (key_mapper::Action::BrightnessUp
                        | key_mapper::Action::BrightnessDown),
                    ) => {
                        let _ = std::thread::spawn(move || {
                            let _ = SystemRunner.run_ok(
                                &Cmd::new("/usr/local/bin/catostv-ctl")
                                    .arg(action.encode())
                                    .timeout(Duration::from_secs(12)),
                            );
                        });
                        return;
                    }
                    Some(key_mapper::Action::App(id)) => {
                        let _ = tx.send(Msg::MappedApp(id));
                        ctx.request_repaint();
                        if appliance && hidden {
                            let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                        }
                        return;
                    }
                }
            } else {
                cmd
            };
            if cmd == ShellCommand::CastPlaying {
                let source = catostv_core::playback::Source::CatTube;
                let mut w = lock(&watch);
                w.foreground = Some(source.app().into());
                w.android_opened = None;
            }
            // Back ×3 / hold Back inside an app (catostv-inputd): switch to
            // CatosTV right here, the UI loop is paused while an app is in
            // front, so queuing it did nothing.
            if matches!(cmd, ShellCommand::Escape) {
                let (appliance, hidden) = {
                    let w = lock(&watch);
                    (w.appliance, w.is_behind())
                };
                if appliance && hidden {
                    // The message goes first, so the very first frame after
                    // the switch already draws Home, not the page left behind.
                    let _ = tx.send(Msg::LeftApp);
                    ctx.request_repaint();
                    let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                    hide_android_window();
                    return;
                }
            }
            if cmd == ShellCommand::Mute && !lock(&mute_key).counts(Instant::now()) {
                return;
            }
            // Quick settings or a volume key while an app is in front:
            // they show on top of the app. The window is moved there from
            // here, its UI loop is paused while it is hidden.
            if matches!(
                cmd,
                ShellCommand::Quick
                    | ShellCommand::VolumeUp
                    | ShellCommand::VolumeDown
                    | ShellCommand::Mute
                    | ShellCommand::VolumeOutputs
            ) {
                let (appliance, hidden) = {
                    let w = lock(&watch);
                    (w.appliance, w.is_behind())
                };
                // A film plays: its control bar draws the volume panel, so
                // the window never comes over the film (two 4K layers to
                // blend made the picture stutter, and it flashed).
                if appliance
                    && cmd != ShellCommand::Quick
                    && let Some(source) = catostv_core::toplevel::list()
                        .ok()
                        .and_then(|list| list.into_iter().find(|t| t.activated))
                        .and_then(|t| catostv_core::playback::Source::from_window(&t.app_id))
                    && catfyn::player_volume(cmd, source)
                {
                    return;
                }
                if appliance && hidden {
                    let _ = tx.send(Msg::OverApp(cmd));
                    ctx.request_repaint();
                    lock(&watch).over = Some(Instant::now());
                    let _ = compositor::shell_over_app(&mut SystemRunner, true);
                    return;
                }
            }
            if let ShellCommand::WiiHand(here) = cmd {
                lock(&watch).hand = here;
            }
            let _ = tx.send(Msg::Ipc(cmd, Instant::now()));
            ctx.request_repaint();
        }) {
            eprintln!("catostv-shell: {e}");
            app.show_toast(&cc.egui_ctx, "Remote shortcuts are unavailable");
        }
        // Tell the Wii Remotes' service that a new interface is listening.
        let _ = Control::Reload.send();
        // Android apps the last interface left open close too (Android
        // itself keeps running, so they reopen quickly): a reload stops all
        // apps.
        if appliance {
            app.jobs.spawn(|| {
                let mut r = SystemRunner;
                for pkg in android::read_tasks() {
                    if android::is_android_home(&pkg) || pkg == "com.android.systemui" {
                        continue;
                    }
                    if let Ok(cmd) = android::stop_cmd(&pkg) {
                        let _ = r.run_ok(&cmd);
                    }
                }
                Msg::Nothing
            });
        }
        spawn_app_watcher(
            app.manager.clone(),
            app.watch.clone(),
            app.screen.clone(),
            app.jobs.sender(),
        );
        if appliance {
            light_when_somebody_is_back(app.watch.clone(), app.power.waker());
        }
        app.reload_apps(&cc.egui_ctx);
        if appliance && !app.prefs.key_guide_seen {
            app.shell.show_key_guide();
        }
        // HDR was just switched on: confirm it, or it turns off by itself.
        if appliance
            && std::fs::read_to_string(prefs::hdr_flag_path()).is_ok_and(|t| t.trim() == "pending")
        {
            app.shell.confirm_hdr();
            app.confirm_deadline = Some(Instant::now() + HDR_CONFIRM);
        }
        // (`catostv-session` leaves this.)
        if appliance && env::runtime_dir().join("catostv-basic-graphics").exists() {
            app.show_toast(
                &cc.egui_ctx,
                "The graphics driver doesn't work. The picture comes without it, slowly",
            );
        }
        app
    }

    fn reload_apps(&mut self, ctx: &egui::Context) {
        let (apps, warnings) = config::load_apps(&env::apps_config_path());
        self.configured = apps;
        self.rebuild_apps();
        if let Some(w) = warnings.first() {
            eprintln!("catostv-shell: {}", warnings.join("; "));
            self.show_toast(ctx, w);
        }
    }

    /// Configured apps first, then installed store / Android apps
    /// (store copies of configured apps are merged, see `apps::merge`).
    fn rebuild_apps(&mut self) {
        let mut apps =
            catostv_core::apps::merge(&self.configured, &self.discovered, |a| a.is_installed());
        apps.extend(website::entries(&self.prefs.websites, &apps, &self.home));
        // Apps whose program is missing are not shown at all;
        // a running one stays so it can be resumed/closed.
        apps.retain(|a| a.is_installed() || self.mgr().is_running(&a.id));
        catostv_core::apps::apply_order(&mut apps, &self.prefs.app_order);
        // Papirus icons where the theme has one.
        for a in &mut apps {
            if let Some(p) = catostv_core::icon_theme::papirus_for(a) {
                a.icon_path = Some(p.to_string_lossy().into_owned());
            }
        }
        let (hidden, visible): (Vec<_>, Vec<_>) = apps
            .into_iter()
            .partition(|app| self.prefs.hidden_apps.contains(&app.id));
        self.hidden_apps = hidden;
        self.installed = visible.iter().map(AppEntry::is_installed).collect();
        let before = std::mem::replace(&mut self.apps, visible);
        self.shell.follow_apps(|i| {
            let app = before.get(i)?;
            self.apps.iter().position(|a| a.id == app.id)
        });
        self.sys.hidden_apps = self
            .hidden_apps
            .iter()
            .map(|entry| AppView {
                entry: entry.clone(),
                installed: entry.is_installed(),
                running: self.is_running(entry),
            })
            .collect();
        self.tell_apps();
    }

    /// What the app watcher should know about the apps' windows.
    fn tell_apps(&self) {
        use catostv_core::playback::Source;
        let app = |a: &AppEntry, hidden: bool| {
            let file = a.flatpak().and_then(|id| desktop::of_flatpak(&id));
            let class = file.and_then(|text| desktop::parse_desktop_entry(&text)?.wm_class);
            desk::App {
                id: a.id.clone(),
                names: desk::names(a, class.as_deref()),
                mouse: self.mouse_for(&a.id).unwrap_or(false),
                android: matches!(a.source, AppSource::Android { .. }),
                hidden,
            }
        };
        let mut apps: Vec<desk::App> = self.apps.iter().map(|a| app(a, false)).collect();
        apps.extend(self.hidden_apps.iter().map(|a| app(a, true)));
        apps.push(desk::App {
            id: android::SESSION_APP_ID.into(),
            android: true,
            ..desk::App::default()
        });
        // CatosTV's own players can be in front without their app.
        let players = [
            Source::CatTube,
            Source::Catfyn,
            Source::Cast,
            Source::Player,
        ];
        apps.extend(players.map(|source| desk::App {
            id: source.window().into(),
            names: vec![source.window().into()],
            mouse: self.mouse_for(source.window()).unwrap_or(false),
            hidden: self.player_hidden(source),
            android: false,
        }));
        // Mouse mode may be on for a window that belongs to no app.
        let strangers = self
            .prefs
            .mouse_apps
            .iter()
            .filter(|(id, on)| *on && desk::is_stranger(id));
        apps.extend(strangers.map(|(id, _)| desk::App {
            id: id.clone(),
            mouse: true,
            ..desk::App::default()
        }));
        lock(&self.watch).apps = Arc::new(apps);
    }

    /// The app in front, or the one before CatosTV came (`Watch::foreground`).
    fn front(&self) -> Option<String> {
        lock(&self.watch).foreground.clone()
    }

    fn set_front(&self, app: Option<String>) {
        lock(&self.watch).foreground = app;
    }

    fn known(&self, id: &str) -> desk::App {
        known(&lock(&self.watch).apps, id)
    }

    /// An app on Home, or a hidden one.
    fn entry(&self, id: &str) -> Option<&AppEntry> {
        let all = self.apps.iter().chain(&self.hidden_apps);
        all.into_iter().find(|a| a.id == id)
    }

    /// Store → Streaming services.
    fn apply_service(&mut self, ctx: &egui::Context, effect: ServiceEffect) {
        match effect {
            ServiceEffect::AddWebsite(site) => self.add_website(ctx, site),
            ServiceEffect::RemoveWebsite(service) => self.remove_website(ctx, service),
            ServiceEffect::GooglePlay(package) => {
                let play = self.apps.iter().find(|a| {
                    matches!(&a.source, AppSource::Android { package } if package == android::PLAY_PACKAGE)
                });
                if let Some(play) = play.map(|a| a.id.clone()) {
                    self.opens(&play);
                }
                self.android(ctx, AndroidTask::StorePage(package.into()));
            }
        }
    }

    /// Put a service's website among the apps.
    fn add_website(&mut self, ctx: &egui::Context, site: website::Added) {
        let (service, id) = (site.id.clone(), website::app_id(&site.id));
        // Nothing of an earlier time comes back, such as a sign-in. (Of a
        // copy that is still closing it goes with that, `handle_lifecycle`.)
        if self.prefs.website(&service).is_none() && !self.pending_forget.contains_key(&id) {
            self.forget_website(ctx, &service);
        }
        self.prefs.add_website(site);
        self.save_prefs(ctx);
        self.rebuild_apps();
        if let Some(app) = self.apps.iter().find(|a| a.id == id) {
            let text = catostv::i18n::tr("%1 is on Home now").replace("%1", &app.name);
            self.show_toast(ctx, &text);
        }
    }

    /// Take a service's website off this TV: the app, and everything
    /// Firefox keeps for it, which signs out there.
    fn remove_website(&mut self, ctx: &egui::Context, service: &str) {
        self.prefs.websites.retain(|w| w.id != service);
        self.save_prefs(ctx);
        let id = website::app_id(service);
        self.pending_restart.remove(&id);
        // Firefox writes there until it is gone (`handle_lifecycle`).
        if self.mgr().close(&id) {
            self.pending_forget.insert(id, service.to_string());
        } else {
            self.forget_website(ctx, service);
        }
        self.rebuild_apps();
    }

    fn forget_website(&mut self, ctx: &egui::Context, service: &str) {
        if let Err(e) = website::forget(&self.home, service) {
            eprintln!("catostv-shell: removing {service}: {e}");
            self.show_toast(ctx, &e.to_string());
        }
        self.empty_website_trash();
    }

    fn empty_website_trash(&self) {
        let home = self.home.clone();
        self.jobs.spawn(move || {
            if let Err(e) = website::empty_trash(&home) {
                eprintln!("catostv-shell: deleting a removed website: {e}");
            }
            Msg::Nothing
        });
    }

    fn save_hidden_prefs(&mut self, ctx: &egui::Context, prefs: prefs::UiPrefs) -> bool {
        match prefs::save(&prefs) {
            Ok(()) => {
                self.prefs = prefs;
                self.rebuild_apps();
                true
            }
            Err(_) => {
                self.show_toast(ctx, "Could not save hidden apps");
                false
            }
        }
    }
    fn player_hidden(&self, source: catostv_core::playback::Source) -> bool {
        catostv_core::hidden_apps::hides_player(&self.hidden_apps, source)
    }
    fn media_item_hidden(&self, item: &Item) -> bool {
        catostv_core::hidden_apps::hides_item(&self.hidden_apps, item)
    }
    fn visible_media(&self) -> fin::Media {
        let mut media = self.media.clone();
        for row in &mut media.home {
            row.items.retain(|item| !self.media_item_hidden(item));
        }
        media.home.retain(|row| !row.items.is_empty());
        media
            .now_playing
            .retain(|item| !self.player_hidden(item.source));
        if self
            .hidden_apps
            .iter()
            .any(|app| app.command == catostv_core::apps::FIN_COMMAND)
        {
            media.home_note = None;
        }
        media
    }
    fn is_running(&self, app: &AppEntry) -> bool {
        self.mgr().is_running(&app.id)
            || (app.command == catostv_core::apps::FIN_COMMAND
                && self.mgr().is_running(catfyn::PLAYER_ID))
            || matches!(&app.source, AppSource::Android { package }
                if self.android_running.contains(package))
    }

    fn views(&self) -> Vec<AppView> {
        self.apps
            .iter()
            .zip(&self.installed)
            .map(|(entry, &installed)| AppView {
                entry: entry.clone(),
                installed,
                running: self.is_running(entry),
            })
            .collect()
    }

    /// The apps as they are now, and with them what is open.
    fn look_around(&mut self) -> Vec<AppView> {
        let views = self.views();
        let hidden = self.hidden_apps.iter().map(|app| self.is_running(app));
        let hidden: Vec<bool> = hidden.collect();
        for (app, running) in self.sys.hidden_apps.iter_mut().zip(hidden) {
            app.running = running;
        }
        self.running.cards = {
            let w = lock(&self.watch);
            desk::cards(&w.open, &w.used, &w.apps, &views)
        };
        // Previews go with what they show.
        let cards = &self.running.cards;
        let gone = |place: &Place| !cards.iter().any(|c| c.place == *place);
        for (place, (shot, blur)) in self.thumbs.extract_if(|place, _| gone(place)) {
            self.images.forget(&shot);
            self.images.forget(&blur);
            for file in [0, 1].map(|turn| shots(&place, turn)).concat() {
                let _ = std::fs::remove_file(file);
            }
        }
        views
    }

    /// Quick settings over the app in front, with that app's controls.
    fn quick_over_app(&mut self) {
        // Which app the controls belong to.
        let front = self.front();
        let front = front.as_deref();
        let player = |f| {
            Some(
                catostv_core::playback::Source::from_window(f)?
                    .label()
                    .into(),
            )
        };
        let name = front
            .and_then(|f| {
                let entry = self.entry(f).map(|a| a.name.clone());
                // CatosTV's own players are apps without an entry; a game out
                // of its launcher is called what its window says.
                entry.or_else(|| player(f)).or_else(|| {
                    let screen = lock(&self.screen);
                    let window = &screen.desk.front()?.window;
                    Some(window.title.clone()).filter(|t| !t.is_empty())
                })
            })
            .or_else(|| front.map(String::from))
            .unwrap_or_else(|| "App".into());
        // Offered as chosen, showing whether it is on right now.
        let live = lock(&self.watch).mouse_live;
        let mouse = front.and_then(|f| self.mouse_for(f)).map(|_| live);
        let own = |f: &str| catostv_core::gamepad::REMOTE_APPS.contains(&f);
        let keyboard = front.is_some_and(|f| !own(f));
        let larger = front.filter(|f| !self.known(f).android).and_then(|_| {
            let desk = &lock(&self.screen).desk;
            desk.is_larger(desk.front()?.window.id)
        });
        self.shell.quick_app = Some(catostv_core::shell::QuickApp {
            name,
            mouse,
            keyboard,
            larger,
            game: front.is_some_and(|f| {
                let app = lock(&self.screen).desk.home_app(f);
                running_game().is_some_and(|g| g.app == app)
            }),
        });
        self.shell.open_quick(true);
    }

    /// Mouse mode for app `id`: as chosen in the Control Center, else as
    /// the app needs (`cursor::starts_on`). `None` for Android apps.
    fn mouse_for(&self, id: &str) -> Option<bool> {
        if id == android::SESSION_APP_ID {
            return None;
        }
        let entry = self.entry(id);
        if entry.is_some_and(|a| matches!(a.source, AppSource::Android { .. })) {
            return None;
        }
        Some(
            self.prefs
                .mouse_choice(id)
                .unwrap_or_else(|| entry.is_some_and(cursor::starts_on)),
        )
    }

    /// Keep Home's background pictures in step with the setting: start or
    /// drop the slideshow, fetch a few pictures when there are none on the
    /// TV yet (the screensaver's collection), and move it along.
    fn tick_home_bg(&mut self, ctx: &egui::Context) {
        use catostv_core::screensaver::{self as ss, Pictures};
        if self.blank_since.is_some() {
            // Black screen: nothing behind it needs frames.
            return;
        }
        if self.prefs.theme == prefs::Theme::Flat {
            self.home_bg = None;
            return;
        }
        let want = self.prefs.home_background.clone();
        if want == "glow" {
            self.home_bg = None;
            return;
        }
        if want == own_picture::KEY {
            let picture = own_picture::path(&self.home);
            if self.home_bg.as_ref().is_none_or(|(k, _)| *k != want) {
                // (Nothing chosen yet, or it couldn't be read: the glow.)
                self.home_bg =
                    (picture.is_file()).then(|| (want, catostv::saver::Slideshow::still(picture)));
            }
            self.move_home_bg(ctx);
            return;
        }
        let kind = Pictures::from_key(&want);
        if self.home_bg.as_ref().is_none_or(|(k, _)| *k != want) {
            let pics = ss::cached(&ss::cache_dir(&self.home, kind));
            self.home_bg = Some((want.clone(), catostv::saver::Slideshow::backdrop(pics)));
        }
        let Some((_, show)) = self.home_bg.as_mut() else {
            return;
        };
        if show.is_empty() && !self.home_bg_fetching {
            self.home_bg_fetching = true;
            let home = self.home.clone();
            self.jobs
                .spawn(move || Msg::HomePictures(want, catostv::saver::fetch(&home, kind)));
        }
        self.move_home_bg(ctx);
    }

    fn move_home_bg(&mut self, ctx: &egui::Context) {
        let Some((_, show)) = self.home_bg.as_mut() else {
            return;
        };
        let px = ctx.content_rect().size() * ctx.pixels_per_point();
        show.tick(ctx, [px.x.round() as u32, px.y.round() as u32]);
        // Keep cross-fades smooth, then let the TV rest between pictures.
        if show.cur.is_some() && show.fade() < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }

    /// Show the screensaver: the pictures on disk at once, a few new ones
    /// and the weather in the background.
    fn start_saver(&mut self) {
        use catostv_core::screensaver::{self as ss, Pictures};
        let kind = Pictures::from_key(&self.prefs.saver_pictures);
        let dir = ss::cache_dir(&self.home, kind);
        eprintln!("catostv: screensaver");
        self.saver = Some(catostv::saver::Slideshow::new(ss::cached(&dir)));
        if !self.saver_fetching {
            self.saver_fetching = true;
            let home = self.home.clone();
            self.jobs
                .spawn(move || Msg::SaverPictures(catostv::saver::fetch(&home, kind)));
        }
        if self
            .weather
            .as_ref()
            .is_none_or(|(_, at)| at.elapsed() > Duration::from_secs(30 * 60))
        {
            self.jobs
                .spawn(|| Msg::Weather(catostv::saver::fetch_weather()));
        }
    }

    /// The screen is black: nothing to show, and a moment later the display
    /// itself goes off (it needs wlopm and swayidle, which wakes it again).
    fn start_blank(&mut self) {
        eprintln!("catostv: idle, screen off");
        self.saver = Some(catostv::saver::Slideshow::new(Vec::new()));
        self.blank_since = Some(Instant::now());
        lock(&self.watch).dark = Dark::Yes;
    }

    /// The screen comes back: forget the black phase, switch the display on.
    fn wake_display(&mut self) {
        self.blank_since = None;
        if lock(&self.watch).is_back() {
            // Nobody has seen yet what they press, nor what they still hold.
            self.mapper.reset();
            self.pointer.let_go();
            self.wake.lit(self.started.elapsed().as_secs_f64());
        }
        self.power.on();
    }

    /// A volume key: change the level and show the panel (or keep it).
    fn volume_key(&mut self, ctx: &egui::Context, cmd: ShellCommand) {
        use catostv_core::volume_panel::{STEP, VolumePanel};
        if self.blank_since.is_some() || self.power.is_off() {
            // Adjusting the volume of a dark TV: Home and the panel on it.
            self.saver = None;
            self.wake_display();
        }
        let e = match cmd {
            ShellCommand::VolumeUp => Some(Effect::VolumeStep(STEP)),
            ShellCommand::VolumeDown => Some(Effect::VolumeStep(-STEP)),
            ShellCommand::VolumeOutputs => None,
            _ => Some(Effect::ToggleMute),
        };
        if self.shell.volume.is_none() {
            self.shell.volume = Some(VolumePanel::default());
            self.volume_since = Instant::now();
            // The outputs list wants fresh sinks.
            self.refresh_soon();
        }
        if cmd == ShellCommand::VolumeOutputs
            && let Some(p) = self.shell.volume.as_mut()
        {
            p.outputs = Some(
                self.sys
                    .sinks
                    .iter()
                    .position(|s| s.is_default)
                    .unwrap_or(0),
            );
        }
        self.keep_volume_panel();
        if let Some(e) = e {
            self.apply(ctx, e);
        }
    }

    /// Time for the screensaver: it is on and the TV has been idle.
    fn saver_due(&self) -> bool {
        self.prefs.screensaver && self.idle_due()
    }

    /// The screensaver is off: an idle TV goes black, and its display off,
    /// after the same time.
    fn blank_due(&self) -> bool {
        !self.prefs.screensaver && self.idle_due()
    }

    /// CatosTV is in front with nothing going on, and nobody has pressed
    /// anything for the idle time.
    fn idle_due(&self) -> bool {
        self.saver.is_none()
            && self.last_input.elapsed()
                >= Duration::from_secs(u64::from(self.prefs.saver_minutes) * 60)
            && self.over_app.is_none()
            && self.launching.is_none()
            && self.confirm_deadline.is_none()
            && self.key_capture_deadline.is_none()
            && self.shell.volume.is_none()
            && !self.sys.android_setup.as_ref().is_some_and(|s| s.running())
            && !self.sys.android_repairing
            && !self.sys.android_restarting
            && !self.sys.updates.apps_installing
    }

    /// Show the new volume at once, and set it unless a newer one comes first.
    fn set_volume(&mut self, percent: u8, unmute: bool) {
        self.sys.volume = Some(audio::VolumeState {
            percent,
            muted: self.sys.volume.is_some_and(|v| v.muted) && !unmute,
        });
        let seq = VOLUME_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        self.jobs.spawn(move || {
            let _guard = lock(&VOLUME_LOCK);
            if VOLUME_SEQ.load(std::sync::atomic::Ordering::SeqCst) != seq {
                return Msg::Nothing;
            }
            Msg::Volume(audio::set(&mut SystemRunner, percent, unmute).map_err(|e| e.to_string()))
        });
    }

    /// The output the user picked in place of the TV (`None`: the TV).
    fn remember_output(&mut self, ctx: &egui::Context, output: Option<String>) {
        if self.prefs.sound_output != output {
            self.prefs.sound_output = output;
            self.save_prefs(ctx);
        }
    }

    /// The page is scrolled then, not the volume.
    fn leave_volume(&mut self, over: Option<Target>) {
        if !matches!(over, Some(Target::Volume(_))) {
            self.shell.volume = None;
        }
    }

    fn keep_volume_panel(&mut self) {
        if let Some(p) = &self.shell.volume {
            self.volume_until = Some(Instant::now() + Duration::from_secs_f32(p.secs()));
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context, text: &str) {
        // In shell.log too: what the TV said is what a report needs.
        eprintln!("catostv: notice: {text}");
        self.toast = Some((
            catostv::i18n::tr(text),
            Instant::now() + Duration::from_secs_f64(TOAST_SECS),
        ));
        ctx.request_repaint();
    }

    fn refresh_system(&mut self) {
        if self.refreshing {
            return;
        }
        let appliance = self.appliance;
        let home = self.home.clone();
        self.refreshing = self.jobs.try_spawn(move || {
            let (s, d) = snapshot(appliance, &home);
            Msg::System(Box::new(s), d)
        });
    }

    fn refresh_soon(&mut self) {
        self.last_refresh = None;
    }

    /// You left Catfyn's player for Home: pause it (it keeps running in the
    /// background, and its tile resumes it). Nothing when no film plays.
    fn pause_catfyn_player(&self) {
        if !self.mgr().is_running(catfyn::PLAYER_ID) {
            return;
        }
        self.jobs.spawn(|| {
            let _ = catostv_core::mpv::ipc_request(
                &catostv_core::jellyfin::player_socket(),
                &[
                    catostv_core::mpv::Arg::Str("set_property"),
                    catostv_core::mpv::Arg::Str("pause"),
                    catostv_core::mpv::Arg::Bool(true),
                ],
            );
            Msg::Nothing
        });
    }

    /// You left an Android app for CatosTV: Android goes to its own home
    /// screen, so the app pauses (see android-home).
    fn send_android_home(&mut self) {
        if self.appliance && self.sys.android.session {
            let (sent, received) = std::sync::mpsc::channel();
            self.android_home.push(received);
            self.jobs.spawn(move || {
                let result = SystemRunner.run_ok(&android::home_cmd()).map(|_| ());
                let message = match &result {
                    Ok(()) => Msg::Nothing,
                    Err(e) => Msg::Toast(e.to_string()),
                };
                let _ = sent.send(result);
                message
            });
        }
    }

    fn return_to_shell(&self) {
        if self.appliance {
            self.jobs.spawn(|| {
                let r = compositor::show_shell_workspace(&mut SystemRunner, true);
                hide_android_window();
                match r {
                    Ok(()) => Msg::Nothing,
                    Err(e) => Msg::Toast(e.to_string()),
                }
            });
        }
    }

    /// Bring an app back: the window of it that was in front last. (A game has
    /// a name of its own; its launcher's name leads to the launcher.)
    fn show_app(&mut self, ctx: &egui::Context, app_id: &str) {
        if !self.appliance {
            return;
        }
        let app = self.known(app_id);
        if app.android {
            return self.show_android(app_id, ANDROID_FIRST_FRAME);
        }
        let window = lock(&self.screen).desk.back_to(&app);
        match window {
            Some(id) => self.show_window(id, app.id),
            None => self.ask_for_a_window(ctx, app_id),
        }
    }

    /// Can Quick settings lead back to this app?
    fn can_show(&self, app_id: &str) -> bool {
        let app = self.known(app_id);
        app.android || lock(&self.screen).desk.back_to(&app).is_some()
    }

    fn show_window(&self, id: u64, app: String) {
        let (watch, screen) = (self.watch.clone(), self.screen.clone());
        let (_, ui) = self.jobs.sender();
        self.jobs.spawn(move || {
            // A blank frame first: what the window shows when it goes
            // behind the app is what flashes up when it next comes over it.
            wait_for_blank(&watch, &ui);
            if lock(&screen).bring(id) {
                return Msg::AppShown;
            }
            lock(&watch).blank = None;
            let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
            Msg::AppWindowGone(app)
        });
    }

    /// What kind of start this is for the app.
    fn start_of(&self, id: &str) -> Start {
        let source = self.entry(id).map(|a| &a.source);
        match (source, self.sys.android.session) {
            (Some(AppSource::Android { .. }), true) => Start::Android,
            (Some(AppSource::Android { .. }), false) => Start::ColdAndroid,
            _ => lock(&self.watch).start_of(id),
        }
    }

    /// Its opening picture shows until it has a window.
    fn opens(&mut self, id: &str) {
        self.launch_start = self.start_of(id);
        self.launching = Some((id.to_string(), Instant::now()));
        self.steam_step = None;
        // What was pressed before is not meant for this picture.
        self.pending_nav.clear();
    }

    /// The picture of an app that does not get a window ends some time, but not
    /// while it is still downloading itself.
    fn follow_opening(&mut self) {
        let Some((id, since)) = &self.launching else {
            return;
        };
        let (id, since) = (id.clone(), since.elapsed());
        let known = self.steam_step.as_ref();
        if known.is_none_or(|(_, at)| at.elapsed() >= Duration::from_millis(500)) {
            self.steam_step = Some((self.updates_itself(&id), Instant::now()));
        }
        let at_work = matches!(self.steam_step, Some((Some(_), _)));
        if since > self.launch_start.limit() && !at_work {
            self.end_launch();
        }
    }

    fn updates_itself(&self, id: &str) -> Option<steam::Step> {
        steam::step(self.entry(id)?, &self.home)
    }

    /// An app runs without a window: it is in the tray, or still starting.
    /// The launch screen shows until it has one.
    fn ask_for_a_window(&mut self, ctx: &egui::Context, app_id: &str) {
        let (app, age) = (self.entry(app_id).cloned(), self.mgr().age(app_id));
        let (Some(app), Some(age)) = (app, age) else {
            return self.shell.go_home();
        };
        let may_be_hidden = age >= self.start_of(&app.id).limit();
        if may_be_hidden && self.updates_itself(&app.id).is_none() {
            let asked = self.mgr().start_again(&app);
            if let Err(e) = asked {
                return self.show_toast(ctx, e.message());
            }
        }
        self.opens(&app.id);
    }

    /// Show Android's window once this app is in front there.
    fn show_android(&self, app_id: &str, android_stable: Duration) {
        if !self.appliance {
            return;
        }
        let entry = self.entry(app_id);
        let name = entry.map_or_else(|| "Android".to_string(), |a| a.name.clone());
        // The Android app being opened, to wait until Android shows it.
        let package = entry.and_then(|a| match &a.source {
            AppSource::Android { package } => Some(package.clone()),
            _ => None,
        });
        let window = match &package {
            Some(package) => android::window_of(package),
            None => "waydroid*".into(),
        };
        let watch = self.watch.clone();
        let (_, ui) = self.jobs.sender();
        self.jobs.spawn(move || {
            let started = Instant::now();
            // Android shows every app in Waydroid's one full-screen window
            // which takes seconds to appear on a cold start;
            // switching before it exists shows whatever else is on the app
            // desktop (Catfyn's player stood in for Play Store),
            // or an empty desktop when it never comes. CatosTV stays
            // in front until the window is there, up to ANDROID_WINDOW_WAIT;
            // without one it stays on Home and says so.
            if !wait_for_window(&window, ANDROID_WINDOW_WAIT) {
                return Msg::AndroidNoWindow(name);
            }
            let window_ready = Instant::now();
            // That one window still shows the app that was in front before
            // until Android has switched (Play Store flashed for a
            // second when SmartTube was opened from Recents, and the other
            // way round). Stay on CatosTV until Android reports the app in
            // front. Confirmed launches already waited for their first
            // draw and preceding Home requests. Other reveal paths still
            // require settled focus before showing the shared window.
            if let Some(pkg) = package.as_deref()
                && !wait_for_android_top(pkg, ANDROID_TOP_WAIT, android_stable)
            {
                return Msg::AndroidDidNotStart(pkg.to_string());
            }
            let focus_ready = Instant::now();
            // (See `show_window`.)
            wait_for_blank(&watch, &ui);
            let blank_ready = Instant::now();
            // Activating Android's own window also selects its desktop.
            // A keyboard desktop switch first adds another handover.
            let switched = match catostv_core::toplevel::activate_fullscreen(&window) {
                Ok(true) => Ok(()),
                Ok(false) => {
                    lock(&watch).blank = None;
                    return Msg::AndroidNoWindow(name);
                }
                Err(e) => Err(e),
            };
            if switched.is_err() {
                lock(&watch).blank = None;
            }
            if let Some(pkg) = package.as_deref() {
                eprintln!(
                    "catostv: {pkg} shown: window {} ms, focus {} ms, blank {} ms, switch {} ms",
                    window_ready.duration_since(started).as_millis(),
                    focus_ready.duration_since(window_ready).as_millis(),
                    blank_ready.duration_since(focus_ready).as_millis(),
                    blank_ready.elapsed().as_millis(),
                );
            }
            match switched {
                Ok(()) => Msg::AppShown,
                Err(e) => Msg::Toast(e.to_string()),
            }
        });
    }

    /// The sound goes to the TV over HDMI (not headphones or a speaker).
    fn sound_on_tv(&self) -> bool {
        self.sys
            .sinks
            .iter()
            .any(|s| s.is_default && s.kind == audio::SinkKind::Hdmi)
    }

    /// Android is the foreground app (an Android app, or Android itself):
    /// `Some(package)` with the app to stop on Close, `Some(None)` when it
    /// is Android's own screen. `None` for every other app.
    fn foreground_android(&self) -> Option<Option<String>> {
        let f = self.front()?;
        if f == android::SESSION_APP_ID {
            return Some(android::read_top().filter(|t| !android::is_android_home(t)));
        }
        match &self.entry(&f)?.source {
            AppSource::Android { package } => Some(Some(package.clone())),
            _ => None,
        }
    }

    fn launch_entry(&mut self, ctx: &egui::Context, app: &AppEntry) {
        if self.prefs.hidden_apps.contains(&app.id) {
            self.show_toast(ctx, "Open this app from Hidden apps in Settings");
            return;
        }
        self.launch_entry_authorized(ctx, app);
    }
    fn launch_entry_authorized(&mut self, ctx: &egui::Context, app: &AppEntry) {
        // Its picture until it is on screen. Not for CatosTV's own screens
        // (they open at once), nor for an app that runs already.
        let there = match &app.source {
            AppSource::Android { package } => self.android_running.contains(package),
            _ => app.is_builtin() || self.mgr().is_running(&app.id),
        };
        if !there {
            self.opens(&app.id);
        }
        if app.command == catostv_core::apps::FIN_COMMAND {
            return self.open_fin(ctx, None);
        }
        if app.command == catostv_core::apps::FILES_COMMAND {
            return self.open_files(ctx);
        }
        if let AppSource::Android { package } = &app.source {
            return self.android(ctx, AndroidTask::Launch(package.clone()));
        }
        if let AppSource::Website { service } = &app.source {
            // Firefox doesn't start with a profile its last run still has.
            if self.mgr().state(&app.id) == AppState::Closing {
                self.pending_restart.insert(app.id.clone());
                return;
            }
            let ready = match self.prefs.website(service) {
                Some(site) => website::prepare(&self.home, site),
                None => return,
            };
            if let Err(e) = ready {
                self.end_launch();
                self.show_toast(ctx, &e.to_string());
                return;
            }
        }
        let launched = self.start_program(app);
        match launched {
            // No "Opening…" banner: the app simply appears.
            Ok(LaunchResult::Started) => {
                let start = self.start_of(&app.id);
                let mut w = lock(&self.watch);
                w.foreground = Some(app.id.clone());
                let new = Started::new(&app.id, Instant::now(), start);
                let hidden = |id: &str| self.hidden_apps.iter().any(|a| a.id == id);
                w.starting.add(new, hidden);
            }
            // Tracked but not Running means it is still closing; never
            // call Resume here (Resume falls back to launch → recursion).
            Ok(LaunchResult::AlreadyRunning) if self.mgr().is_running(&app.id) => {
                self.set_front(Some(app.id.clone()));
                self.show_app(ctx, &app.id);
            }
            Ok(LaunchResult::AlreadyRunning) => self.show_toast(
                ctx,
                &catostv::i18n::tr("%1 is still closing…").replace("%1", &app.name),
            ),
            Err(e) => {
                self.end_launch();
                self.show_toast(ctx, e.message());
            }
        }
    }

    fn start_program(&self, app: &AppEntry) -> catostv_core::Result<LaunchResult> {
        let app = steam::as_chosen(app, self.prefs.steam_big_picture);
        self.mgr().launch(&app)
    }

    /// In front again, but the display is still drawn for the game that was
    /// there: nothing of CatosTV shows in that size.
    fn waits_for_display(&mut self, ctx: &egui::Context) -> bool {
        let over = self.over_app.is_some() || lock(&self.watch).over.is_some();
        let zoomed = self.zoomed.load(std::sync::atomic::Ordering::Relaxed);
        if zoomed {
            self.zoomed_at = Some(Instant::now());
        }
        // (This window hears of its size a moment after the display has it.)
        let just = self.zoomed_at.is_some_and(|t| t.elapsed() < ZOOM_ENDS);
        if over || !(zoomed || just && smaller_than_display(ctx)) {
            self.zoom_ends = None;
            return false;
        }
        ctx.request_repaint();
        let since = self.zoom_ends.get_or_insert_with(Instant::now);
        since.elapsed() < ZOOM_ENDS
    }

    /// The launched app is on screen, or will not be: the splash fades out.
    fn end_launch(&mut self) {
        if let Some((id, _)) = self.launching.take() {
            self.launch_end = Some((id, Instant::now()));
        }
    }

    fn launch(&mut self, ctx: &egui::Context, index: usize) {
        if let Some(app) = self.apps.get(index).cloned() {
            self.launch_entry(ctx, &app);
        }
    }

    /// Start the Waydroid session if it is not running. Returns false (and
    /// shows why) when Android cannot start.
    fn ensure_android_session(&mut self, ctx: &egui::Context, quiet: bool) -> bool {
        if !self.sys.android.initialized {
            if !quiet {
                self.show_toast(ctx, "Set up Android first (Settings → Android apps)");
            }
            return false;
        }
        let session = android::session_app_entry();
        if !self.mgr().is_running(&session.id) && !self.sys.android.session {
            let started = self.mgr().launch(&session);
            if let Err(e) = started {
                if !quiet {
                    self.show_toast(ctx, e.message());
                }
                return false;
            }
            if !quiet && self.launching.is_none() {
                self.show_toast(ctx, "Starting Android…");
            }
        }
        self.android_started = true;
        true
    }

    /// Run an Android task on a background job. Cold launches wait until
    /// Android answers; warm launches use the boot watcher's status. CatosTV stays in front
    /// until the app has been launched (switching
    /// early showed whatever app was last on the app desktop).
    fn android(&mut self, ctx: &egui::Context, task: AndroidTask) {
        if matches!(task, AndroidTask::OpenAurora)
            && self.hidden_apps.iter().any(|app| {
                matches!(&app.source, AppSource::Android { package } if package == android::AURORA_PACKAGE)
            })
        {
            self.show_toast(ctx, "Open this app from Hidden apps in Settings");
            return;
        }
        if self.sys.android_restarting {
            self.show_toast(ctx, "Restarting Android…");
            return;
        }
        let quiet = matches!(task, AndroidTask::InstallAurora);
        let opens_app = matches!(
            task,
            AndroidTask::Launch(_) | AndroidTask::StorePage(_) | AndroidTask::OpenAurora
        );
        let stale_socket = self.sys.android.session
            && android::session_is_stale(Path::new(android::SESSION_CONFIG));
        let stale_size = self.appliance
            && self.sys.android.session
            && opens_app
            && std::fs::read_to_string(
                catostv_core::env::runtime_dir().join(android::SESSION_OUTPUTS),
            )
            .is_ok_and(|start| {
                let now = display::usual(&self.sys.outputs, &self.display);
                android::session_display_changed(&start, &now, &self.display.primary)
            });
        if stale_socket || stale_size {
            eprintln!("catostv: restarting Android after a display change");
            self.sys.android_restarting = true;
            if !quiet {
                self.show_toast(ctx, "Restarting Android…");
            }
            self.jobs.spawn(move || {
                let mut sleep = |d: Duration| std::thread::sleep(d);
                let mut runner = SystemRunner;
                let result = if stale_size {
                    android::restart(&mut runner, &mut sleep)
                } else {
                    android::stop_stale_session(&mut runner, &mut sleep)
                };
                Msg::AndroidRetry(task, result.map_err(|error| error.to_string()))
            });
            return;
        }
        if !self.ensure_android_session(ctx, quiet) {
            return;
        }
        let home = self.home.clone();
        let aurora = self
            .sys
            .android_image
            .as_deref()
            .map_or(self.prefs.android_variant == "vanilla", |image| {
                image.ends_with("-vanilla")
            });
        let home_requests = if opens_app {
            std::mem::take(&mut self.android_home)
        } else {
            Vec::new()
        };
        self.jobs.spawn(move || {
            let mut r = SystemRunner;
            let opened = |result: catostv_core::Result<()>, pkg: &str| match result {
                Ok(()) => Msg::AndroidOpened(pkg.to_string()),
                Err(e) if e.to_string().contains("timed out") => Msg::AndroidFailed(
                    "Android is not responding. Settings → Android → Restart Android".into(),
                ),
                Err(e) => Msg::AndroidFailed(e.to_string()),
            };
            let launch = |r: &mut dyn Runner, pkg: &str| -> Msg {
                let result = android::open_app(
                    r,
                    pkg,
                    &home_requests,
                    android::is_booted(),
                    android::read_top().as_deref(),
                    &mut std::thread::sleep,
                );
                opened(result, pkg)
            };
            if let AndroidTask::Launch(pkg) = &task {
                return launch(&mut r, pkg);
            }
            if let AndroidTask::StorePage(pkg) = &task {
                let booted = android::is_booted();
                let sleep = &mut std::thread::sleep;
                let result = android::open_play_page(&mut r, pkg, &home_requests, booted, sleep);
                return opened(result, android::PLAY_PACKAGE);
            }
            let mut sleep = |d: Duration| std::thread::sleep(d);
            let apps = match android::wait_until_ready(&mut r, android::READY_TIMEOUT, &mut sleep) {
                Ok(apps) => apps,
                Err(e) => {
                    // Logged either way: a silent miss here is why Home had
                    // no Android icons.
                    eprintln!("catostv: Android task skipped: {e}");
                    return if quiet {
                        Msg::Nothing
                    } else {
                        Msg::Toast(e.to_string())
                    };
                }
            };
            // Every Android app gets a Home icon through CatosTV's own
            // desktop files.
            // Icons for apps installed since Android booted; icon
            // removal counts only answers from a booted Android.
            let made = android::ensure_icons(&mut r, &home, &apps);
            let tv_changed = android::sync_tv_desktops(&home, &apps, android::is_booted()) || made;
            if tv_changed {
                eprintln!("catostv: Android icons updated ({} apps)", apps.len());
            }
            match task {
                AndroidTask::Launch(_) | AndroidTask::StorePage(_) => {
                    unreachable!("launch handled before app refresh")
                }
                AndroidTask::InstallApk(path) => {
                    // Through Android's package manager as root
                    // (Waydroid's own install service is broken on the TV
                    // 16 image).
                    let mut sleep = |d: Duration| std::thread::sleep(d);
                    let installed =
                        android::install_apk_as_root(&mut r, &home, Path::new(&path), &mut sleep);
                    if let Ok(apps) = android::list_apps(&mut r) {
                        android::ensure_icons(&mut r, &home, &apps);
                        android::sync_tv_desktops(&home, &apps, android::is_booted());
                    }
                    match installed {
                        Ok(Some(app)) => {
                            Msg::ApkDone(catostv::i18n::tr("%1 installed").replace("%1", &app.name))
                        }
                        Ok(None) => Msg::ApkDone(
                            "Android added no new app. Already installed, or it refused this APK"
                                .into(),
                        ),
                        Err(e) => Msg::ApkDone(e.to_string()),
                    }
                }
                AndroidTask::OpenAurora => {
                    match android::install_aurora_if_missing(&mut r, &home, &mut sleep) {
                        Ok(_) => launch(&mut r, android::AURORA_PACKAGE),
                        Err(e) => Msg::Toast(e.to_string()),
                    }
                }
                // Installing it makes Waydroid write its .desktop file, so
                // the next refresh shows Aurora Store on Home.
                AndroidTask::InstallAurora => {
                    // Android just booted: size its layout for the TV first.
                    let _ = SystemRunner.run(&android::density_cmd());
                    if !aurora {
                        return if tv_changed {
                            Msg::Refresh
                        } else {
                            Msg::Nothing
                        };
                    }
                    match android::install_aurora_if_missing(&mut r, &home, &mut sleep) {
                        Ok(_) => Msg::Refresh,
                        Err(error) => {
                            eprintln!("catostv: Aurora Store install failed: {error}");
                            Msg::Toast(
                                catostv::i18n::tr("Could not install Aurora Store: %1")
                                    .replace("%1", &error.to_string()),
                            )
                        }
                    }
                }
            }
        });
    }

    /// Once per shell start: when Android is set up, boot it in the
    /// background so Android apps open instantly, and make sure Aurora
    /// Store is installed (it then appears on Home).
    fn autostart_android(&mut self, ctx: &egui::Context) {
        if !self.sys.android.initialized
            || self.sys.android_setup.as_ref().is_some_and(|s| s.running())
            || self.sys.android_repairing
            || self.sys.android_restarting
        {
            return;
        }
        if !self.android_started {
            self.android(ctx, AndroidTask::InstallAurora);
            self.android_started = true;
            self.android_kept_at = Some(Instant::now());
            return;
        }
        // Keep it running: when the session ended (stopped by hand, or it
        // fell over), start it again quietly, at most every 30 s.
        let up =
            self.sys.android.session || self.mgr().is_running(&android::session_app_entry().id);
        if !up
            && self.appliance
            && self
                .android_kept_at
                .is_none_or(|t| t.elapsed() > Duration::from_secs(30))
        {
            self.android_kept_at = Some(Instant::now());
            self.ensure_android_session(ctx, true);
        }
    }

    fn save_prefs(&mut self, ctx: &egui::Context) {
        if let Err(e) = prefs::save(&self.prefs) {
            self.show_toast(
                ctx,
                &catostv::i18n::tr("Could not save: %1").replace("%1", &e.to_string()),
            );
        }
    }

    fn apply_wii(&mut self, ctx: &egui::Context, effect: WiiEffect) {
        match effect {
            WiiEffect::Save(config) => {
                if let Err(e) = config.save() {
                    let text = catostv::i18n::tr("Could not save: %1");
                    self.show_toast(ctx, &text.replace("%1", &e.to_string()));
                }
                self.sys.wii.config = *config;
                let _ = Control::Reload.send();
            }
            WiiEffect::Pair => {
                let (tx, ui) = self.jobs.sender();
                self.wii.search(move |search, event| {
                    let _ = tx.send(Msg::WiiPair(search, event));
                    ui.request_repaint();
                });
            }
            WiiEffect::Rumble(remote) => _ = Control::Rumble(remote, RUMBLE_MS).send(),
            WiiEffect::Lights(remote) => _ = Control::Lights(remote).send(),
            WiiEffect::Unpick => _ = Control::Unpick.send(),
        }
    }

    /// Settings → Bluetooth → Wii Remote: keep the service to what the open
    /// page needs, and take in what it says.
    fn tick_wii(&mut self, ctx: &egui::Context, focused: bool) {
        if !self.shell.wii_pairing() {
            self.wii.stop_search();
        }
        // Behind an app, or under the screensaver, the remote is a remote.
        let want = if focused && self.over_app.is_none() && self.saver.is_none() {
            self.shell.wii_watch(&self.sys)
        } else {
            WiiWatch::Off
        };
        let now = Instant::now();
        self.wii.watch(want, now);
        if want == WiiWatch::Off {
            return;
        }
        if self.wii.follow(&mut self.sys.wii, now) {
            self.shell.on_wii_status(keys::now(ctx), &self.sys);
        }
        ctx.request_repaint_after(wii_status::FRAME);
    }

    /// What the Wii Remote's hand is on.
    fn under_hand(&self) -> Option<Target> {
        let at = self.pointer_at.filter(|_| self.hand.is_here())?;
        view::hit_test(&self.hits, at)
    }

    /// A page is taken along with the hand that holds it, or with two fingers:
    /// the selection goes on with it. A slider goes where the hand is, and so
    /// does an app that is picked up: returns that place, and whether it is
    /// chosen.
    fn take_along(
        &mut self,
        p: &pointer::Frame,
        by_hand: bool,
        actions: &mut Vec<Action>,
    ) -> Option<(Target, bool)> {
        let (by, begins) = p.drag?;
        let at = self.pointer_at?;
        if begins {
            let space = if by_hand { BESIDE * self.unit } else { 0.0 };
            let over = view::held(&self.hits, at, space);
            self.drag.begin(over.map(|(r, _)| r), by_hand, self.unit);
            let over = over.map(|(_, t)| t);
            self.slider = over.filter(|t| t.is_level());
            self.leave_volume(over);
        }
        // The pointer's events are made for apps, which go further.
        let scale = if by_hand { PAGE_STEP as f32 } else { 1.0 };
        let (right, down) = self.drag.go(by * scale);
        if by_hand && self.shell.moving {
            let to = view::hit_test(&self.hits, at + self.drag.by());
            return to.map(|t| (t, false));
        }
        let steps = |n: i32, on, back| {
            let action = if n > 0 { on } else { back };
            std::iter::repeat_n(action, n.unsigned_abs().min(5) as usize)
        };
        actions.extend(steps(down, Action::Down, Action::Up));
        let Some(slider) = self.slider else {
            actions.extend(steps(right, Action::Right, Action::Left));
            return None;
        };
        let x = at.x + self.drag.sideways()?;
        let level = view::level_at(&self.hits, slider, x).filter(|t| *t != slider)?;
        self.slider = Some(level);
        Some((level, true))
    }

    /// Beside a dialog there is nothing to press, although a click there
    /// closes it. Without one the same target is a page's back button.
    fn is_button(&self, t: Target) -> bool {
        t != Target::Outside || self.shell.overlay().is_none()
    }

    fn sync_key_mapper(&self) {
        lock(&self.watch).key_mapper_open = self.shell.key_mapper_open();
    }

    fn save_key_mapping(
        &mut self,
        ctx: &egui::Context,
        code: u16,
        action: Option<key_mapper::Action>,
    ) {
        let mut next = self.prefs.clone();
        match action {
            Some(action) => {
                next.key_map.insert(code, action);
            }
            None => {
                next.key_map.remove(&code);
            }
        }
        let config = compositor::config_path(&self.home);
        let result = key_mapper::apply(&mut SystemRunner, &config, &next.key_map).and_then(|()| {
            if let Err(e) = prefs::save(&next) {
                if let Err(rollback) =
                    key_mapper::apply(&mut SystemRunner, &config, &self.prefs.key_map)
                {
                    eprintln!("catostv-shell: could not restore remote key mappings: {rollback}");
                }
                return Err(e.into());
            }
            Ok(())
        });
        match result {
            Ok(()) => {
                lock(&self.watch).key_map = next.key_map.clone();
                self.prefs = next;
            }
            Err(e) => {
                eprintln!("catostv-shell: could not save remote key mapping: {e}");
                self.show_toast(ctx, "Could not save remote key mapping");
            }
        }
    }

    fn save_display(&mut self, ctx: &egui::Context) {
        if let Err(e) = display::save_prefs(&self.display) {
            self.show_toast(
                ctx,
                &catostv::i18n::tr("Could not save display settings: %1")
                    .replace("%1", &e.to_string()),
            );
        }
    }

    /// Spawn a job whose result is "refresh" on success, a toast on error.
    fn job(&self, f: impl FnOnce(&mut SystemRunner) -> catostv_core::Result<()> + Send + 'static) {
        self.jobs.spawn(move || match f(&mut SystemRunner) {
            Ok(()) => Msg::Refresh,
            Err(e) => Msg::Toast(e.to_string()),
        });
    }

    fn close_app(&mut self, app: &AppEntry) {
        if app.is_builtin() {
            self.mgr().close(catfyn::PLAYER_ID);
        } else if let AppSource::Android { package } = &app.source {
            self.android_running.retain(|p| p != package);
            let package = package.clone();
            self.job(move |r| android::stop_cmd(&package).and_then(|c| r.run_ok(&c).map(|_| ())));
        } else {
            self.mgr().close(&app.id);
        }
    }

    /// End these at once.
    fn stop_all(&self, parts: Vec<Part>) {
        for part in &parts {
            if let Part::App(id) = part {
                self.mgr().stop(id);
            }
        }
        let known = running::known(&self.running.cards, &self.views());
        let sampler = self.sampler.clone();
        self.jobs.spawn(move || {
            for part in &parts {
                if !programs::stop(part, &known) {
                    eprintln!("catostv-shell: {part:?} does not stop");
                }
            }
            Msg::Usage(lock(&sampler).sample(&known))
        });
    }

    fn apply(&mut self, ctx: &egui::Context, effect: Effect) {
        if catostv_core::hidden_apps::blocks_shortcut(&self.hidden_apps, &effect) {
            self.show_toast(ctx, "Open this app from Hidden apps in Settings");
            return;
        }
        match effect {
            Effect::Launch(i) => self.launch(ctx, i),
            Effect::ShowPerformance(on) => {
                self.prefs.performance = on;
                self.save_prefs(ctx);
            }
            Effect::SteamOpens { big } => {
                self.prefs.steam_big_picture = Some(big);
                self.save_prefs(ctx);
            }
            Effect::MoveApp { from, to } => {
                if from < self.apps.len() && to < self.apps.len() {
                    apps::carry(&mut self.apps, from, to);
                    apps::carry(&mut self.installed, from, to);
                    self.prefs.app_order = self.apps.iter().map(|a| a.id.clone()).collect();
                    if let Err(e) = prefs::save(&self.prefs) {
                        eprintln!("catostv-shell: saving the app order: {e}");
                    }
                }
            }
            Effect::ResumeNowPlaying(source) => {
                let Some(item) = self
                    .media
                    .now_playing
                    .iter()
                    .find(|p| p.source == source)
                    .cloned()
                else {
                    return;
                };
                let player = item.source.window();
                self.set_front(Some(player.into()));
                let window = lock(&self.screen).desk.window_of(&self.known(player));
                let (watch, screen) = (self.watch.clone(), self.screen.clone());
                let (_, ui) = self.jobs.sender();
                self.jobs.spawn(move || {
                    let Some(window) = window else {
                        return Msg::PlayerGone(source);
                    };
                    if item.paused {
                        let _ = catostv_core::mpv::ipc_request(
                            &env::runtime_dir().join(item.source.socket()),
                            &[
                                catostv_core::mpv::Arg::Str("set_property"),
                                catostv_core::mpv::Arg::Str("pause"),
                                catostv_core::mpv::Arg::Bool(false),
                            ],
                        );
                    }
                    wait_for_blank(&watch, &ui);
                    if lock(&screen).show(window) {
                        return Msg::AppShown;
                    }
                    lock(&watch).blank = None;
                    Msg::PlayerGone(source)
                });
            }
            Effect::Resume(i) => {
                let Some(app) = self.apps.get(i).cloned() else {
                    return;
                };
                // Launching an Android app that runs brings it to the front.
                if let AppSource::Android { package } = &app.source {
                    return self.android(ctx, AndroidTask::Launch(package.clone()));
                }
                // Catfyn's tile while a video plays: back to the video.
                if app.is_builtin() {
                    if self.mgr().is_running(catfyn::PLAYER_ID) {
                        self.set_front(Some(catfyn::PLAYER_ID.into()));
                        self.show_app(ctx, catfyn::PLAYER_ID);
                    } else {
                        self.open_fin(ctx, None);
                    }
                    return;
                }
                if !self.mgr().is_running(&app.id) {
                    return self.launch(ctx, i);
                }
                self.set_front(Some(app.id.clone()));
                if self.appliance {
                    self.show_app(ctx, &app.id);
                } else {
                    self.show_toast(ctx, &format!("{} is in its own window", app.name));
                }
            }
            Effect::ShowWindow(id) => {
                let place = Place::Window(id);
                let Some(card) = self.running.cards.iter().find(|c| c.place == place) else {
                    return;
                };
                let entry = card.entry.and_then(|i| self.apps.get(i));
                let app = match (entry, Source::from_window(&card.class)) {
                    // CatosTV's own players go by their own name.
                    (Some(app), _) if !app.is_builtin() => app.id.clone(),
                    (_, Some(player)) => player.window().into(),
                    _ => card.app.clone(),
                };
                self.set_front(Some(app.clone()));
                self.show_window(id, app);
            }
            Effect::CloseWindow(id) => {
                self.asked.push((id, Instant::now()));
                let screen = self.screen.clone();
                self.jobs.spawn(move || {
                    lock(&screen).act(id, Act::Close);
                    Msg::Nothing
                });
            }
            Effect::Close(i) => {
                if let Some(app) = self.apps.get(i).cloned() {
                    self.close_app(&app);
                }
            }
            Effect::CloseHiddenApp(id) => {
                let app = self.hidden_apps.iter().find(|a| a.id == id);
                if let Some(app) = app.cloned() {
                    self.close_app(&app);
                }
            }
            Effect::StopApp(i) => {
                let id = match self.apps.get(i) {
                    Some(app) if app.is_builtin() => catfyn::PLAYER_ID.into(),
                    Some(app) => app.id.clone(),
                    None => return,
                };
                self.stop_all(vec![Part::App(id)]);
            }
            Effect::CloseProgram(mut parts) => {
                // (Some of it may have been started here.)
                parts.retain(|p| !matches!(p, Part::App(id) if self.mgr().close(id)));
                let known = running::known(&self.running.cards, &self.views());
                self.jobs.spawn(move || {
                    for part in &parts {
                        programs::close(part, &known);
                    }
                    Msg::Nothing
                });
            }
            Effect::StopProgram(parts) => self.stop_all(parts),
            Effect::Restart(i) => {
                let Some(app) = self.apps.get(i).cloned() else {
                    return;
                };
                if self.mgr().close(&app.id) {
                    self.pending_restart.insert(app.id.clone());
                } else {
                    self.launch(ctx, i);
                }
            }
            Effect::HideApp(id) => {
                if self
                    .views()
                    .iter()
                    .any(|app| app.entry.id == id && app.running)
                {
                    self.show_toast(ctx, "Close the app first");
                    return;
                }
                if self.apps.iter().any(|app| app.id == id) && !self.prefs.hidden_apps.contains(&id)
                {
                    let mut prefs = self.prefs.clone();
                    prefs.hidden_apps.push(id);
                    if self.save_hidden_prefs(ctx, prefs) {
                        self.show_toast(ctx, "Moved to hidden apps");
                    }
                }
            }
            Effect::UnhideApp(id) => {
                let mut prefs = self.prefs.clone();
                prefs.hidden_apps.retain(|hidden| hidden != &id);
                if self.save_hidden_prefs(ctx, prefs) {
                    self.show_toast(ctx, "App is visible again");
                }
            }
            Effect::LaunchHiddenApp(id) => {
                if let Some(app) = self.hidden_apps.iter().find(|app| app.id == id).cloned() {
                    self.launch_entry_authorized(ctx, &app);
                }
            }
            Effect::CheckHiddenPin { ticket, pin } => {
                let wait = self.pin_attempts.wait(Instant::now());
                if wait > 0 {
                    self.shell.on_hidden_pin_error(
                        ticket,
                        catostv::i18n::tr("Try again in %1 seconds")
                            .replace("%1", &wait.to_string()),
                        false,
                    );
                    return;
                }
                let Some(hash) = self.prefs.hidden_pin_hash.clone() else {
                    self.shell.on_hidden_pin_error(
                        ticket,
                        catostv::i18n::tr("PIN is not configured"),
                        false,
                    );
                    return;
                };
                self.jobs.spawn(move || {
                    Msg::HiddenPinChecked(ticket, catostv::hidden_pin::verify(&pin, &hash))
                });
            }
            Effect::SaveHiddenPin { ticket, pin } => {
                self.jobs.spawn(move || {
                    Msg::HiddenPinCreated(ticket, catostv::hidden_pin::create(&pin))
                });
            }
            Effect::Uninstall(i) => {
                let Some(app) = self.apps.get(i).cloned() else {
                    return;
                };
                match app.source {
                    AppSource::Flatpak { app_id } => {
                        self.shell.on_store_job(&app_id, Some(StoreJob::Removing));
                        self.store_job(app_id, true);
                    }
                    AppSource::Android { package } => {
                        self.show_toast(
                            ctx,
                            &catostv::i18n::tr("Removing %1…").replace("%1", &app.name),
                        );
                        let home = self.home.clone();
                        self.jobs.spawn(move || {
                            match android::remove_app(&mut SystemRunner, &package) {
                                Ok(()) => {
                                    android::forget_app_desktops(&home, &package);
                                    Msg::AndroidRemoved(package, app.name)
                                }
                                Err(e) => Msg::Toast(e.to_string()),
                            }
                        });
                    }
                    AppSource::Website { service } => self.remove_website(ctx, &service),
                    AppSource::Configured => {}
                }
            }
            Effect::SetWifi(on) => self.job(move |r| net::set_wifi(r, on)),
            Effect::SetBluetooth(on) => self.job(move |r| bluetooth::set_power(r, on)),
            // From the level on screen, so quick presses add up in order
            // (parallel relative steps finished in any order), and only
            // the newest one is applied.
            Effect::VolumeStep(delta) => match self.sys.volume {
                // Already full on the TV's speakers: turn the TV itself up.
                Some(v) if delta > 0 && v.percent >= 100 && !v.muted && self.sound_on_tv() => {
                    if let Some(dev) = cec::kernel_device() {
                        self.jobs.spawn(move || {
                            // Drop repeats while the TV is still handling the last CEC command.
                            let Ok(_guard) = VOLUME_LOCK.try_lock() else {
                                return Msg::Nothing;
                            };
                            if let Err(e) = SystemRunner.run_ok(&cec::tv_volume_cmd(&dev, true)) {
                                eprintln!("catostv-shell: TV volume: {e}");
                            }
                            Msg::Nothing
                        });
                    }
                }
                Some(v) => {
                    let percent = (i16::from(v.percent) + i16::from(delta)).clamp(0, 100) as u8;
                    self.set_volume(percent, delta > 0);
                }
                None => self.jobs.spawn(move || {
                    Msg::Volume(audio::step(&mut SystemRunner, delta).map_err(|e| e.to_string()))
                }),
            },
            Effect::SetVolume(percent) => self.set_volume(percent, percent > 0),
            Effect::ToggleMute => self.jobs.spawn(|| {
                let _guard = lock(&VOLUME_LOCK);
                Msg::Volume(audio::mute_pressed(&mut SystemRunner).map_err(|e| e.to_string()))
            }),
            Effect::Power(action) => {
                self.leave_to_shell = true;
                if action == power::PowerAction::Suspend {
                    if self
                        .wake
                        .sleep_blocked(self.started.elapsed().as_secs_f64())
                    {
                        eprintln!("catostv: just woke up; not going back to sleep");
                        return;
                    }
                    // Wake up on Home, not on Quick settings' "Sleep".
                    self.shell.go_home();
                    self.mapper.reset();
                }
                let appliance = self.appliance;
                self.job(move |r| power::perform(r, action, appliance));
            }
            Effect::RestartShell => {
                // Apps started by this shell would become untracked, so close
                // them; the session's autostart loop restarts the shell.
                self.mgr().close_all();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Effect::CheckUpdates => {
                if !self.sys.updates.checking {
                    self.updates_checked_at = Some(Instant::now());
                    self.sys.updates.checking = true;
                    self.jobs.spawn(|| {
                        Msg::UpdateCheck(catostv_core::updates::check(&mut SystemRunner))
                    });
                }
            }
            Effect::CheckAppUpdates => {
                if self.shell.page == Page::Store
                    && self.shell.current_store_cat() == catostv_core::shell::StoreCat::Updates
                {
                    self.check_catos_apps(true);
                }
                if self.sys.flatpak_available
                    && !self.sys.updates.apps_checking
                    && !self.sys.updates.apps_installing
                {
                    self.sys.updates.apps_checking = true;
                    self.sys.updates.apps_result = None;
                    let home = self.home.clone();
                    self.jobs.spawn(move || {
                        Msg::AppUpdateCheck(
                            flatpak::available_updates(&mut SystemRunner, &home)
                                .map_err(|e| e.to_string()),
                        )
                    });
                }
            }
            Effect::InstallUpdate => {
                // Nothing that runs is changed, so nothing has to be closed.
                self.update_asked = Some(std::time::SystemTime::now());
                self.sys.updates.install = Some(InstallState::Running("check".into(), None));
                self.job(|r| r.run_ok(&catostv_core::updates::install_cmd()).map(|_| ()));
            }
            Effect::ReturnToVersion => {
                self.leave_to_shell = true;
                let appliance = self.appliance;
                self.job(move |r| {
                    r.run_ok(&catostv_core::updates::back_cmd()).map_err(|_| {
                        catostv_core::Error::msg("There is no version to go back to")
                    })?;
                    power::perform(r, power::PowerAction::Reboot, appliance)
                });
            }
            Effect::SetEthernetIp { connection, config } => {
                self.job(move |r| net::set_ethernet_ip(r, &connection, &config))
            }
            Effect::DebugSsh(mode) => self.jobs.spawn(move || {
                let result = catostv_core::debug::run_unit(
                    &mut SystemRunner,
                    mode.unit(),
                    "Changing Debug SSH",
                );
                Msg::DebugSsh(mode, result.map_err(|e| e.to_string()))
            }),
            Effect::Permissions(app_id, permit) => {
                let home = self.home.clone();
                self.jobs.spawn(move || {
                    let r = &mut SystemRunner;
                    let done = permit.map_or(Ok(()), |p| permissions::apply(r, &app_id, p));
                    let now = permissions::read(r, &home, &app_id);
                    Msg::Permissions {
                        app_id,
                        now: now.map_err(|e| e.to_string()),
                        failed: done.err().map(|e| e.to_string()),
                    }
                });
            }
            Effect::SetKeyboardLayout(layout) => {
                let paths = keyboard::environment_paths(&self.home);
                self.job(move |r| keyboard::apply_layout(r, &paths, layout));
            }
            Effect::DebugPassword(pw) => self.jobs.spawn(move || {
                use catostv_core::debug;
                let staged = debug::stage_password(Path::new(debug::PASSWORD_STAGE), &pw)
                    .map_err(|e| {
                        catostv_core::Error::msg(format!("Could not set the password: {e}"))
                    })
                    .and_then(|()| {
                        debug::run_unit(
                            &mut SystemRunner,
                            debug::PASSWORD_UNIT,
                            "Setting the password",
                        )
                    });
                let _ = std::fs::remove_file(debug::PASSWORD_STAGE);
                match staged {
                    Ok(()) => Msg::Toast("Password changed".into()),
                    Err(e) => Msg::Toast(e.to_string()),
                }
            }),
            Effect::DebugRemoveOld => self.job(|r| {
                use catostv_core::debug;
                debug::run_unit(r, debug::REMOVE_OK_UNIT, "Removing the old login")
            }),
            Effect::ScanWifi => self
                .jobs
                .spawn(|| Msg::WifiScan(net::scan(&mut SystemRunner).map_err(|e| e.to_string()))),
            Effect::ConnectWifi { ssid, password } => self.jobs.spawn(move || {
                let r = net::connect(&mut SystemRunner, &ssid, password.as_deref())
                    .map_err(|e| e.to_string());
                Msg::WifiConnect(ssid, r)
            }),
            Effect::ReloadApps => {
                self.reload_apps(ctx);
                self.show_toast(ctx, "App list reloaded");
            }
            Effect::LeaveApp => {
                // Escape gesture from catostv-inputd. Only act when an app is
                // in front: inside CatosTV, Back already navigates.
                if !keys::window_focused(ctx) {
                    if self.foreground_android().is_some() {
                        self.send_android_home();
                    }
                    self.pause_catfyn_player();
                    self.shell.go_home();
                    self.return_to_shell();
                }
            }
            Effect::BtScan => self.jobs.spawn(|| {
                Msg::BtScan(bluetooth::scan(&mut SystemRunner, 12).map_err(|e| e.to_string()))
            }),
            Effect::BtPair(mac) => self.jobs.spawn(move || {
                let mut r = SystemRunner;
                let res = bluetooth::pair_trust_connect(&mut r, &mac)
                    .map(|_| {
                        bluetooth::info(&mut r, &mac)
                            .map(|i| i.name)
                            .unwrap_or_else(|_| mac.clone())
                    })
                    .map_err(|e| e.to_string());
                Msg::BtPaired(mac, res)
            }),
            Effect::BtConnect(mac) => self.job(move |r| bluetooth::connect(r, &mac)),
            Effect::BtDisconnect(mac) => self.job(move |r| bluetooth::disconnect(r, &mac)),
            Effect::BtForget(mac) => self.job(move |r| bluetooth::remove(r, &mac)),
            Effect::Wii(effect) => self.apply_wii(ctx, effect),
            Effect::Service(effect) => self.apply_service(ctx, effect),
            Effect::VpnUp { uuid, name } => self.jobs.spawn(move || {
                Msg::VpnDone(
                    catostv_core::vpn::up(&mut SystemRunner, &uuid, &name)
                        .map(|()| catostv::i18n::tr("VPN on: %1").replace("%1", &name))
                        .map_err(|e| e.to_string()),
                )
            }),
            Effect::VpnDown(uuid) => self.jobs.spawn(move || {
                Msg::VpnDone(
                    catostv_core::vpn::down(&mut SystemRunner, &uuid)
                        .map(|()| String::new())
                        .map_err(|e| e.to_string()),
                )
            }),
            Effect::VpnAutoconnect(uuid, on) => {
                self.job(move |r| catostv_core::vpn::set_autoconnect(r, &uuid, on))
            }
            Effect::VpnRemove(uuid) => self.job(move |r| catostv_core::vpn::remove(r, &uuid)),
            Effect::VpnFindFiles => {
                let home = self.home.clone();
                self.jobs.spawn(move || {
                    let _ = std::fs::create_dir_all(home.join("Downloads"));
                    let dirs = catostv_core::vpn::file_dirs(&home);
                    Msg::VpnFiles(catostv_core::vpn::find_files(&dirs))
                });
            }
            Effect::VpnImport(path) => self.jobs.spawn(move || {
                let scratch = catostv_core::env::runtime_dir();
                Msg::VpnDone(
                    catostv_core::vpn::import(&mut SystemRunner, &path, &scratch)
                        .map(|name| {
                            catostv::i18n::tr("Added %1. Turn it on in the list")
                                .replace("%1", &name)
                        })
                        .map_err(|e| e.to_string()),
                )
            }),
            Effect::SetMode { output, mode } => {
                self.confirm_deadline = Some(
                    Instant::now() + Duration::from_secs(catostv_core::shell::DISPLAY_CONFIRM_SECS),
                );
                self.jobs.spawn(move || {
                    match display::set_mode(&mut SystemRunner, &output, &mode) {
                        Ok(()) => Msg::Refresh,
                        Err(e) => Msg::ModeFailed(e.to_string()),
                    }
                });
            }
            Effect::RevertMode { output, mode } => {
                self.confirm_deadline = None;
                self.job(move |r| match mode {
                    Some(m) => display::set_mode(r, &output, &m),
                    None => display::set_preferred(r, &output),
                });
            }
            Effect::KeepMode { output, mode } => {
                self.confirm_deadline = None;
                if self.display.output != output {
                    if mode.is_none() {
                        return; // automatic already
                    }
                    self.display.scale = None;
                }
                self.display.output = output;
                self.display.mode = mode.map(|m| m.key());
                self.save_display(ctx);
            }
            Effect::SetScale { output, percent } => {
                // Saved (and shown) at once; applied when the presses stop,
                // so stepping 100 → 200 % reconfigures the TV once, not four
                // times ("glitchy").
                let scale = percent as f32 / 100.0;
                if self.display.output != output {
                    self.display.mode = None;
                }
                self.display.output = output.clone();
                self.display.scale = Some(scale);
                self.save_display(ctx);
                self.pending_scale = Some((output, scale, Instant::now() + SCALE_SETTLE));
            }
            Effect::SetSafeArea(p) => {
                self.display.safe_area_pct = p;
                self.save_display(ctx);
            }
            Effect::SetVideoOutput(output) => {
                let old = std::mem::replace(&mut self.display.primary, output);
                match display::save_prefs(&self.display) {
                    Ok(()) => self.pending_video_output = true,
                    Err(e) => {
                        self.display.primary = old;
                        self.show_toast(ctx, &format!("Could not save TV output: {e}"));
                    }
                }
            }
            Effect::SetAdaptiveSync { output, on } => {
                self.job(move |r| display::set_adaptive_sync(r, &output, on))
            }
            Effect::SetSink(id) => {
                let sinks = &mut self.sys.sinks;
                let Some(sink) = sinks.iter().find(|s| s.id == id).cloned() else {
                    return;
                };
                // Shown at once; the switch itself is quick, the next full
                // refresh is not.
                sinks.iter_mut().for_each(|x| x.is_default = x.id == id);
                // Remembered, or the TV would take the sound again at the
                // next start. Headphones get it while they are connected.
                if sink.kind != audio::SinkKind::Bluetooth {
                    let other = (sink.kind != audio::SinkKind::Hdmi).then(|| sink.key().into());
                    self.remember_output(ctx, other);
                }
                self.job(move |r| audio::use_sink(r, &sink));
            }
            Effect::ApplyHdmiProfile => {
                if let Some(h) = self.sys.hdmi_hint.clone() {
                    self.remember_output(ctx, None);
                    self.job(move |r| audio::set_card_profile(r, &h.card, &h.profile));
                }
            }
            Effect::SetHdmiProfile(profile) => {
                self.remember_output(ctx, None);
                self.job(move |r| audio::set_card_profile(r, &profile.card, &profile.profile));
            }
            Effect::SetAccent(name) => {
                theme::set_accent(&name);
                self.prefs.accent = name;
                self.save_prefs(ctx);
            }
            Effect::SetLang(name) => {
                catostv::i18n::apply(&name);
                self.prefs.lang = name;
                self.save_prefs(ctx);
            }
            Effect::SetClock24(on) => {
                self.prefs.clock_24h = on;
                self.save_prefs(ctx);
            }
            Effect::SetCastEnabled(on) => {
                let old = self.prefs.cast_enabled;
                self.prefs.cast_enabled = on;
                if let Err(e) = prefs::save(&self.prefs) {
                    self.prefs.cast_enabled = old;
                    self.show_toast(
                        ctx,
                        &catostv::i18n::tr("Could not save: %1").replace("%1", &e.to_string()),
                    );
                }
            }
            Effect::SetTheme(choice) => {
                theme::set_theme(choice);
                self.prefs.theme = choice;
                self.save_prefs(ctx);
            }
            Effect::SetScreensaver(on) => {
                self.prefs.screensaver = on;
                self.save_prefs(ctx);
            }
            Effect::SetHomeBackground(kind) => {
                self.prefs.home_background = kind;
                self.save_prefs(ctx);
            }
            Effect::SetSaverPictures(kind) => {
                self.prefs.saver_pictures = kind;
                self.save_prefs(ctx);
            }
            Effect::SetSaverMinutes(m) => {
                self.prefs.saver_minutes = m;
                self.save_prefs(ctx);
            }
            Effect::Screensaver => {
                self.leave_to_shell = true;
                self.shell.go_home();
                self.start_saver();
                self.put_down.begin(Instant::now());
            }
            Effect::SetFinAutoplay(on) => {
                self.prefs.fin_autoplay = on;
                self.save_prefs(ctx);
            }
            Effect::SetFinCountdown(secs) => {
                self.prefs.fin_countdown = secs;
                self.save_prefs(ctx);
            }
            Effect::SetPadNav(on) => {
                self.prefs.pad_nav = on;
                self.save_prefs(ctx);
            }
            Effect::SetPadLayout { device, nintendo } => {
                self.prefs.set_nintendo_for(&device, nintendo);
                self.save_prefs(ctx);
            }
            Effect::SearchMedia(q) => {
                let accounts: Vec<jf::Account> = self
                    .media
                    .accounts
                    .home_accounts()
                    .into_iter()
                    .cloned()
                    .collect();
                if !accounts.is_empty() {
                    let device = self.media.accounts.device_id.clone();
                    self.jobs.spawn(move || {
                        // A short pause: the next letter usually follows.
                        std::thread::sleep(Duration::from_millis(250));
                        // Jellyfin's and Plex's hits together.
                        let items = accounts
                            .iter()
                            .flat_map(|a| catfyn::search(&device, a, &q, 8).unwrap_or_default())
                            .collect();
                        Msg::SearchMedia(q, items)
                    });
                }
            }
            Effect::SetAndroidVariant(v) => {
                self.prefs.android_variant = v;
                self.save_prefs(ctx);
            }
            Effect::KeyCapture(on) => {
                self.sync_key_mapper();
                self.key_capture_deadline = on.then(|| {
                    let timeout = Duration::from_secs(catostv_core::shell::KEY_CAPTURE_SECS);
                    self.last_input = Instant::now();
                    ctx.request_repaint_after(timeout);
                    self.last_input + timeout
                });
                if let Err(e) = self.key_capture.sync(on) {
                    eprintln!("catostv-shell: remote key capture: {e}");
                    self.show_toast(ctx, "Remote key capture is unavailable");
                }
            }
            Effect::SaveKeyMapping(code, action) => self.save_key_mapping(ctx, code, action),
            Effect::PadCapture(on) => {
                let flag = catostv_core::gamepad::capture_flag();
                let _ = if on {
                    std::fs::write(&flag, b"1")
                } else {
                    std::fs::remove_file(&flag).or_else(|e| {
                        if e.kind() == std::io::ErrorKind::NotFound {
                            Ok(())
                        } else {
                            Err(e)
                        }
                    })
                };
            }
            Effect::SetPadBinding(action, code) => {
                self.prefs.set_pad_binding(action.key(), code);
                self.save_prefs(ctx);
                self.show_toast(
                    ctx,
                    &format!(
                        "{} is now {}",
                        catostv_core::gamepad::button_name(code),
                        action.label()
                    ),
                );
            }
            Effect::ClearPadBindings => {
                self.prefs.clear_pad_bindings();
                self.save_prefs(ctx);
            }
            Effect::SetHdr(on) => {
                self.prefs.hdr = on;
                self.save_prefs(ctx);
                let flag = prefs::hdr_flag_path();
                // "pending" until confirmed after the restart (KeepHdr).
                let written = if on {
                    std::fs::write(&flag, "pending\n")
                } else {
                    std::fs::remove_file(&flag).or_else(|e| {
                        if e.kind() == std::io::ErrorKind::NotFound {
                            Ok(())
                        } else {
                            Err(e)
                        }
                    })
                };
                if let Err(e) = written {
                    self.show_toast(
                        ctx,
                        &catostv::i18n::tr("Could not switch HDR: %1")
                            .replace("%1", &e.to_string()),
                    );
                    return;
                }
                if self.appliance {
                    // catostv-session reads the flag when it (re)starts labwc and
                    // falls back to SDR by itself if labwc then fails.
                    self.show_toast(
                        ctx,
                        if on {
                            "Turning HDR on…"
                        } else {
                            "Turning HDR off…"
                        },
                    );
                    self.mgr().close_all();
                    self.job(|r| r.run_ok(&Cmd::new("labwc").arg("--exit")).map(|_| ()));
                }
            }
            Effect::KeepHdr => {
                self.confirm_deadline = None;
                if let Err(e) = std::fs::write(prefs::hdr_flag_path(), "1\n") {
                    self.show_toast(
                        ctx,
                        &catostv::i18n::tr("Could not keep HDR: %1").replace("%1", &e.to_string()),
                    );
                }
            }
            Effect::StoreSearch(q) => self.jobs.spawn(move || {
                let mut r = SystemRunner;
                let res = flatpak::ensure_flathub_user(&mut r)
                    .and_then(|_| flatpak::search(&mut r, &q))
                    .map(|v| {
                        v.into_iter()
                            .filter(|a| !flatpak::is_addon_id(&a.id))
                            .map(|a| StoreItem {
                                id: a.id,
                                name: a.name,
                                blurb: a.description,
                            })
                            .collect()
                    })
                    .map_err(|e| e.to_string());
                Msg::StoreResults(res)
            }),
            Effect::StoreDetails(id) => {
                let home = self.home.clone();
                self.jobs.spawn(move || {
                    let res = flatpak::read_appstream(&mut SystemRunner, &home)
                        .map_err(|e| e.to_string())
                        .and_then(|xml| {
                            flatpak::parse_app_details(&xml, &id)
                                .ok_or_else(|| catostv::i18n::tr("No details for this app yet"))
                        });
                    Msg::StoreDetails(id, res)
                });
            }
            Effect::StoreInstall(id) => self.store_job(id, false),
            Effect::StoreUninstall(id) => self.store_job(id, true),
            Effect::StoreOpen(id) => {
                let entry = self
                    .apps
                    .iter()
                    .find(|a| matches!(&a.source, AppSource::Flatpak { app_id } if *app_id == id))
                    .cloned();
                match entry {
                    Some(e) => self.launch_entry(ctx, &e),
                    None => self.show_toast(ctx, "The app is not ready yet. Try again"),
                }
            }
            Effect::OpenCatosApp(app) => {
                if self.prefs.hidden_apps.iter().any(|id| id == app.id())
                    || self
                        .hidden_apps
                        .iter()
                        .any(|entry| app.matches_entry(entry))
                {
                    return;
                }
                let packaged = app
                    .package_launcher()
                    .filter(|p| find_executable(p).is_some());
                let entry = self
                    .apps
                    .iter()
                    .find(|entry| app.matches_entry(entry) && entry.is_installed())
                    .cloned();
                let entry = match (packaged, entry) {
                    (Some(program), Some(mut entry)) => {
                        entry.command = program.into();
                        Some(entry)
                    }
                    (Some(program), None) => Some(app.local_entry(program.to_string())),
                    (None, Some(entry)) => Some(entry),
                    (None, None) if app == CatosApp::Catfyn => {
                        Some(app.local_entry(catostv_core::apps::FIN_COMMAND.into()))
                    }
                    _ => None,
                };
                if let Some(entry) = entry {
                    self.launch_entry(ctx, &entry);
                } else {
                    self.show_toast(ctx, "The app is not ready yet. Try again");
                }
            }
            Effect::InstallCatosApp(app) => {
                if !self.appliance
                    || self.shell.catos_store.checking
                    || self.shell.catos_store.installing.is_some()
                {
                    return;
                }
                // It wouldn't be part of the version that waits for a restart.
                let updates = &self.sys.updates;
                let running = matches!(updates.install, Some(InstallState::Running(..)));
                if running || updates.versions.ready.is_some() {
                    self.show_toast(
                        ctx,
                        "The system update comes first. Try again after the restart",
                    );
                    return;
                }
                if self.jobs.try_spawn(move || {
                    Msg::CatosAppInstalled(
                        SystemRunner
                            .run_ok(&first_party::install_cmd(app))
                            .map(|_| ())
                            .map_err(|e| e.to_string()),
                    )
                }) {
                    self.shell.catos_store.installing = Some(app);
                } else {
                    self.show_toast(ctx, "Could not install the app package");
                }
            }
            Effect::CopyCatosRepository(app) => {
                if let Some(url) = app.repository() {
                    ctx.copy_text(url.to_string());
                    self.show_toast(ctx, "Repository link copied");
                }
            }
            Effect::UpdateApps => {
                if self.sys.updates.apps_installing
                    || self.sys.updates.apps_checking
                    || !self.shell.store_jobs.is_empty()
                {
                    return;
                }
                self.sys.updates.apps_installing = true;
                self.sys.updates.apps_result = None;
                self.show_toast(ctx, "Updating store apps…");
                self.jobs.spawn(|| {
                    Msg::AppUpdatesDone(
                        flatpak::update_all(&mut SystemRunner).map_err(|e| e.to_string()),
                    )
                });
            }
            Effect::AndroidSetup => {
                self.show_toast(ctx, "Setting up Android…");
                self.job(|r| android::start_setup(r));
            }
            Effect::BrowseApks(dir) => {
                let home = self.home.clone();
                self.jobs.spawn(move || {
                    Msg::Apks(Ok(match dir {
                        Some(d) => android::list_apk_dir(Path::new(&d)),
                        None => {
                            android::mount_removable(&mut SystemRunner);
                            android::apk_roots(&home)
                        }
                    }))
                })
            }
            Effect::InstallApk(path) => {
                let file = path.rsplit('/').next().unwrap_or(&path).to_string();
                self.show_toast(
                    ctx,
                    &catostv::i18n::tr("Installing %1…").replace("%1", &file),
                );
                self.android(ctx, AndroidTask::InstallApk(path));
            }
            Effect::AndroidOpenStore => self.android(ctx, AndroidTask::OpenAurora),
            Effect::AndroidOpenSettings => self.android(
                ctx,
                AndroidTask::Launch(android::TV_SETTINGS_PACKAGE.to_string()),
            ),
            Effect::AndroidRestart => {
                if self.sys.android_restarting
                    || self.sys.android_repairing
                    || !self.sys.android.initialized
                {
                    return;
                }
                self.sys.android_restarting = true;
                self.android_running.clear();
                self.android_started = false;
                if self.foreground_android().is_some() {
                    self.set_front(None);
                    self.return_to_shell();
                }
                self.show_toast(ctx, "Restarting Android…");
                self.jobs.spawn(|| {
                    Msg::AndroidRestartDone(
                        android::restart(&mut SystemRunner, &mut std::thread::sleep)
                            .map_err(|error| error.to_string()),
                    )
                });
            }
            Effect::AndroidRepair => {
                if self.sys.android_restarting || self.sys.android_repairing {
                    return;
                }
                self.sys.android_repairing = true;
                self.android_running.clear();
                self.android_started = false;
                self.job(|r| r.run_ok(&android::repair_cmd()).map(|_| ()));
            }
            Effect::KdeAccept(id) => self.job(move |r| kdeconnect::accept_pairing(r, &id)),
            Effect::KdeReject(id) => self.job(move |r| kdeconnect::reject_pairing(r, &id)),
            Effect::KdePing(id) => self.job(move |r| kdeconnect::ping(r, &id)),
            Effect::KdeUnpair(id) => self.job(move |r| kdeconnect::unpair(r, &id)),
            Effect::AppMouse(on) => {
                if let Some(id) = self.front() {
                    self.prefs.set_mouse_choice(&id, on);
                    self.save_prefs(ctx);
                    self.tell_apps();
                }
            }
            Effect::AppLarger(on) => {
                let mut screen = lock(&self.screen);
                let Some(game) = screen.desk.front().map(|o| desk::stranger(&o.window)) else {
                    return;
                };
                self.prefs.set_larger(&game, on);
                screen.desk.choose(&self.prefs.larger_apps);
                drop(screen);
                self.save_prefs(ctx);
            }
            Effect::AppEndGame => {
                let ended = running_game().map(|g| lend::end(&g, Path::new("/proc")));
                if let Some(Err(e)) = ended {
                    eprintln!("catostv-shell: ending the game: {e}");
                }
            }
            // Its window is the game's: closing that one leads to the games.
            Effect::AppCloseWithGame => {
                if let Some(game) = running_game() {
                    self.mgr().close(&game.app);
                }
                self.leave_to_shell = true;
                self.shell.go_home();
            }
            Effect::AppKeyboard => {
                let mut w = lock(&self.watch);
                w.keyboard = w.foreground.clone();
            }
            Effect::AppWindow(action) => {
                use catostv_core::toplevel::WindowAction;
                let closes = action == WindowAction::Close;
                // Android's one full-screen window is never closed or
                // resized from CatosTV: once the compositor closes it, the
                // display HAL ignores that Android task until it ends, and
                // every sized configure is a display re-plug.
                // Close stops the app inside Android instead.
                if let Some(package) = self.foreground_android() {
                    if closes {
                        self.leave_to_shell = true;
                        if let Some(package) = package {
                            self.android_running.retain(|p| p != &package);
                            self.job(move |r| {
                                android::stop_cmd(&package).and_then(|c| r.run_ok(&c).map(|_| ()))
                            });
                        }
                        self.shell.go_home();
                    }
                    return;
                }
                let act = match action {
                    WindowAction::Close => Act::Close,
                    WindowAction::Minimize => Act::Minimize,
                    WindowAction::Fullscreen(on) => Act::Fullscreen(on),
                };
                // The launcher of a game is there again when it ends, and a
                // question it may ask first is seen.
                let (window, behind) = {
                    let desk = &lock(&self.screen).desk;
                    (desk.front().map(|o| o.window.id), desk.behind().is_some())
                };
                let screen = self.screen.clone();
                self.jobs.spawn(move || match window {
                    Some(id) if lock(&screen).act(id, act) => Msg::Nothing,
                    _ => Msg::Toast("The app's window is gone".into()),
                });
                if closes && !behind {
                    self.leave_to_shell = true;
                    self.shell.go_home();
                }
            }
            Effect::OpenFiles => self.open_files(ctx),
            Effect::Files(e) => self.files_effect(ctx, e),
            Effect::OpenFin => self.open_fin(ctx, None),
            Effect::FinDetails(item) if catostv_core::cattube::is_cattube(&item) => {
                self.open_cattube(ctx, &item)
            }
            Effect::FinDetails(item) => {
                // An item on Home belongs to one of the home accounts: open
                // Catfyn on that one.
                if let Some(i) = self.media.accounts.for_item(&item).and_then(|h| {
                    self.media.accounts.list.iter().position(|a| {
                        a.user_id == h.user_id && a.server == h.server && a.backend == h.backend
                    })
                }) && i != self.media.accounts.active
                {
                    self.media.accounts.active = i;
                    self.save_accounts(ctx);
                }
                self.open_fin(ctx, Some(item))
            }
            Effect::FinPlayHome(item) if catostv_core::cattube::is_cattube(&item) => {
                self.open_cattube(ctx, &item)
            }
            Effect::FinPlayHome(item) => match self.media.accounts.for_item(&item).cloned() {
                Some(a) => self.fin_play(ctx, a, item, false),
                None => self.open_fin(ctx, None),
            },
            Effect::Fin(e) => self.fin_effect(ctx, e),
            // Over the app already: closing what shows goes back to it.
            Effect::ReturnToApp if self.over_app.is_some() => {}
            Effect::ReturnToApp => match self.front() {
                Some(id) => self.show_app(ctx, &id),
                None => self.shell.go_home(),
            },
            Effect::KdePair(id) => {
                self.show_toast(ctx, "Accept the request on your phone");
                self.job(move |r| kdeconnect::pair(r, &id));
            }
            Effect::KeyGuideSeen => {
                if !self.prefs.key_guide_seen {
                    self.prefs.key_guide_seen = true;
                    let _ = prefs::save(&self.prefs);
                }
            }
            Effect::Toast(t) => self.show_toast(ctx, &t),
        }
    }

    // ------------------------------------------------------------ Catfyn

    fn open_files(&mut self, ctx: &egui::Context) {
        let home = self.home.clone();
        let (files, effects) = catostv_core::files::Files::open(catostv_core::files::places(&home));
        self.shell.files = Some(files);
        for effect in effects {
            self.files_effect(ctx, effect);
        }
        self.jobs.spawn(move || {
            android::mount_removable(&mut SystemRunner);
            Msg::FilesListed(String::new(), Ok(catostv_core::files::places(&home)))
        });
    }

    fn files_effect(&mut self, ctx: &egui::Context, e: catostv_core::files::FilesEffect) {
        use catostv_core::files::{self, FilesEffect};
        match e {
            FilesEffect::List(dir) => self.jobs.spawn(move || {
                let p = std::path::Path::new(&dir);
                let r = if p.is_dir() {
                    Ok(files::list_dir(p))
                } else {
                    Err(catostv::i18n::tr("This folder is gone"))
                };
                Msg::FilesListed(dir, r)
            }),
            FilesEffect::Background(entry) => {
                let home = self.home.clone();
                self.jobs.spawn(move || {
                    let from = Path::new(&entry.path);
                    let done = own_picture::take(&mut SystemRunner, from, &home);
                    Msg::OwnPicture(done.map_err(|e| e.to_string()))
                });
            }
            FilesEffect::Play(entry) => {
                const PLAYER_ID: &str = "catostv-files-player";
                if self.mgr().is_running(PLAYER_ID) {
                    self.mgr().close(PLAYER_ID);
                    std::thread::sleep(Duration::from_millis(300));
                }
                let mut argv: Vec<String> = [
                    "mpv",
                    "--fullscreen",
                    "--force-window=immediate",
                    "--idle=no",
                    "--keep-open=no",
                    "--no-terminal",
                    "--ytdl=no",
                    "--image-display-duration=inf",
                    "--wayland-app-id=catostv-files-player",
                    "--input-conf=~/.config/catostv/catfyn-input.conf",
                    "--script=~/.config/catostv/catfyn-osd.lua",
                    "--osc=no",
                    "--osd-duration=1500",
                ]
                .iter()
                .map(|s| s.to_string())
                .collect();
                let (r, g, b) = catostv::theme::accent_rgb();
                argv.push(format!(
                    "--script-opts=catfyn_osd-accent={r:02x}{g:02x}{b:02x}"
                ));
                argv.push(format!("--force-media-title={}", entry.name));
                argv.push(format!(
                    "--input-ipc-server={}",
                    env::runtime_dir()
                        .join(catostv_core::playback::Source::Player.socket())
                        .display()
                ));
                argv.push("--".into());
                argv.push(entry.path.clone());
                let app = AppEntry {
                    id: PLAYER_ID.into(),
                    name: entry.name.clone(),
                    subtitle: String::new(),
                    icon: "folder".into(),
                    accent: "orange".into(),
                    command: catostv_core::desktop::join_command(&argv),
                    singleton: true,
                    icon_path: None,
                    source: AppSource::Configured,
                };
                let launched = self.mgr().launch(&app);
                match launched {
                    Ok(_) => self.set_front(Some(PLAYER_ID.into())),
                    Err(e) => self.show_toast(ctx, e.message()),
                }
            }
            FilesEffect::InstallApk(path) => {
                let file = path.rsplit('/').next().unwrap_or(&path).to_string();
                self.show_toast(
                    ctx,
                    &catostv::i18n::tr("Installing %1…").replace("%1", &file),
                );
                self.android(ctx, AndroidTask::InstallApk(path));
            }
            FilesEffect::Delete(path) => {
                let p = std::path::PathBuf::from(&path);
                if !files::writable(&self.home, &p) {
                    return self.show_toast(ctx, "This cannot be deleted here");
                }
                self.files_job(ctx, move || {
                    let meta = std::fs::symlink_metadata(&p)?;
                    if meta.is_dir() {
                        std::fs::remove_dir_all(&p)
                    } else {
                        std::fs::remove_file(&p)
                    }
                });
            }
            FilesEffect::Rename { path, new_name } => {
                let p = std::path::PathBuf::from(&path);
                if !files::writable(&self.home, &p) || !files::valid_name(&new_name) {
                    return self.show_toast(ctx, "This cannot be renamed here");
                }
                let to = p.with_file_name(new_name.trim());
                self.files_job(ctx, move || {
                    if to.exists() {
                        return Err(std::io::Error::other(catostv::i18n::tr(
                            "A file with that name exists",
                        )));
                    }
                    std::fs::rename(&p, &to)
                });
            }
            FilesEffect::NewFolder { dir, name } => {
                let d = std::path::PathBuf::from(&dir);
                if !(files::writable(&self.home, &d)
                    || d == self.home
                    || d.starts_with("/run/media")
                    || d.starts_with("/media")
                    || d.starts_with("/mnt"))
                    || !files::valid_name(&name)
                {
                    return self.show_toast(ctx, "A folder cannot be made here");
                }
                let p = d.join(name.trim());
                self.files_job(ctx, move || std::fs::create_dir(&p));
            }
            FilesEffect::Paste { source, dir, cut } => {
                let src = std::path::PathBuf::from(&source);
                let d = std::path::PathBuf::from(&dir);
                let Some(name) = src.file_name().map(|n| n.to_os_string()) else {
                    return;
                };
                let dest = d.join(&name);
                if dest == src || dest.starts_with(&src) {
                    return self.show_toast(ctx, "Already here");
                }
                if cut && !files::writable(&self.home, &src) {
                    return self.show_toast(ctx, "This cannot be moved from here");
                }
                self.show_toast(
                    ctx,
                    &catostv::i18n::tr(if cut { "Moving %1…" } else { "Copying %1…" })
                        .replace("%1", &name.to_string_lossy()),
                );
                self.files_job(ctx, move || {
                    if dest.exists() {
                        return Err(std::io::Error::other(catostv::i18n::tr(
                            "A file with that name exists",
                        )));
                    }
                    if cut && std::fs::rename(&src, &dest).is_ok() {
                        return Ok(());
                    }
                    copy_tree(&src, &dest)?;
                    if cut {
                        if src.is_dir() {
                            std::fs::remove_dir_all(&src)?;
                        } else {
                            std::fs::remove_file(&src)?;
                        }
                    }
                    Ok(())
                });
            }
            FilesEffect::CannotOpen(entry) => self.show_toast(
                ctx,
                &catostv::i18n::tr("Nothing on the TV opens %1 files")
                    .replace("%1", &entry.kind.label().to_lowercase()),
            ),
        }
    }

    /// Run a file operation off the UI, then list the folder shown again
    /// (or show the error).
    fn files_job(
        &mut self,
        ctx: &egui::Context,
        op: impl FnOnce() -> std::io::Result<()> + Send + 'static,
    ) {
        let _ = ctx;
        let Some(dir) = self
            .shell
            .files
            .as_ref()
            .and_then(|f| f.current_dir())
            .map(|d| d.path.clone())
        else {
            return;
        };
        self.jobs.spawn(move || {
            let r = op().map_err(|e| e.to_string());
            match r {
                Ok(()) => {
                    let listing = catostv_core::files::list_dir(std::path::Path::new(&dir));
                    Msg::FilesListed(dir, Ok(listing))
                }
                Err(e) => Msg::FilesFailed(dir, e),
            }
        });
    }

    fn open_fin(&mut self, ctx: &egui::Context, details: Option<Item>) {
        let (mut f, effects) = Fin::open(&self.media.accounts);
        if let Some(item) = details
            && self.media.accounts.active().is_some()
        {
            f.stack.push(fin::Screen::Details { item, index: 0 });
        }
        self.shell.fin = Some(f);
        for e in effects {
            self.fin_effect(ctx, e);
        }
    }

    fn save_accounts(&mut self, ctx: &egui::Context) {
        catfyn::remember_accounts(&self.media.accounts);
        if let Err(e) = jf::save_accounts(&self.home, &self.media.accounts) {
            self.show_toast(
                ctx,
                &catostv::i18n::tr("Could not save the account: %1").replace("%1", &e.to_string()),
            );
        }
    }

    fn fin_effect(&mut self, ctx: &egui::Context, e: FinEffect) {
        let device = self.media.accounts.device_id.clone();
        let active = self.media.accounts.active().cloned();
        match e {
            FinEffect::Discover => self
                .jobs
                .spawn(|| Msg::FinServers(jf::discover(Duration::from_millis(2500)))),
            FinEffect::Login {
                server,
                user,
                password,
            } => self
                .jobs
                .spawn(move || Msg::FinLogin(catfyn::login(&device, &server, &user, &password))),
            FinEffect::DiscoverPlex => self.jobs.spawn(|| {
                Msg::FinPlexServers(catostv_core::plex::discover_local(Duration::from_millis(
                    300,
                )))
            }),
            FinEffect::PlexPin => {
                use std::sync::atomic::Ordering;
                let generation = self.plex_wait.fetch_add(1, Ordering::SeqCst) + 1;
                let wait = self.plex_wait.clone();
                let (tx, rctx) = self.jobs.sender();
                std::thread::spawn(move || {
                    let send = |m: Msg| {
                        let _ = tx.send(m);
                        rctx.request_repaint();
                    };
                    let (pin, code) = match catfyn::plex_pin(&device) {
                        Ok(p) => p,
                        Err(e) => return send(Msg::FinPlexPin(Err(e))),
                    };
                    send(Msg::FinPlexPin(Ok(code)));
                    // Wait for the code to be entered (Plex keeps it for
                    // 15 minutes); leaving the screen stops this.
                    let started = Instant::now();
                    while wait.load(Ordering::SeqCst) == generation {
                        std::thread::sleep(Duration::from_secs(2));
                        if started.elapsed() > Duration::from_secs(14 * 60) {
                            return send(Msg::FinPlexPin(Err(catostv::i18n::tr(
                                "The code expired. Press OK for a new one",
                            ))));
                        }
                        if wait.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        if let Ok(Some(token)) = catfyn::plex_check(&device, pin) {
                            let r = catfyn::plex_servers(&device, &token)
                                .map(|(id, name, servers)| (id, name, token, servers));
                            return send(Msg::FinPlexLinked(r));
                        }
                    }
                });
            }
            FinEffect::PlexStop => {
                self.plex_wait
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            FinEffect::PlexUse {
                server,
                user_id,
                user_name,
                cloud_token,
            } => self.jobs.spawn(move || {
                Msg::FinLogin(catfyn::plex_connect(
                    &device,
                    &server,
                    &user_id,
                    &user_name,
                    &cloud_token,
                ))
            }),
            FinEffect::PlexAddress(address) => self
                .jobs
                .spawn(move || Msg::FinLogin(catfyn::plex_local(&device, &address))),
            FinEffect::LoadHome => {
                if let Some(a) = active {
                    let id = a.user_id.clone();
                    self.jobs
                        .spawn(move || Msg::FinHome(id, catfyn::home(&device, &a)));
                }
            }
            FinEffect::LoadLibrary(lib) => {
                if let Some(a) = active {
                    self.jobs.spawn(move || {
                        let r = catfyn::library(&device, &a, &lib);
                        Msg::FinLibrary(lib, r)
                    });
                }
            }
            FinEffect::LoadSeasons(series) => {
                if let Some(a) = active {
                    self.jobs.spawn(move || {
                        let r = catfyn::seasons(&device, &a, &series);
                        Msg::FinSeasons(series, r)
                    });
                }
            }
            FinEffect::LoadEpisodes { series, season } => {
                if let Some(a) = active {
                    self.jobs.spawn(move || {
                        let r = catfyn::episodes(&device, &a, &series, &season);
                        Msg::FinEpisodes(season, r)
                    });
                }
            }
            FinEffect::Play { item, from_start } => {
                if let Some(a) = active {
                    self.fin_play(ctx, a, *item, from_start);
                }
            }
            FinEffect::SwitchAccount(i) => {
                if i < self.media.accounts.list.len() {
                    self.media.accounts.active = i;
                    self.save_accounts(ctx);
                    self.last_media_refresh = None;
                }
            }
            FinEffect::SetIncognito(i, on) => {
                if let Some(a) = self.media.accounts.list.get_mut(i) {
                    a.incognito = on;
                    self.save_accounts(ctx);
                    self.last_media_refresh = None;
                    self.show_toast(
                        ctx,
                        if on {
                            "Incognito: kept off Home"
                        } else {
                            "Shown on Home again"
                        },
                    );
                }
            }
            FinEffect::SignOut(i) => {
                self.media.accounts.remove(i);
                self.save_accounts(ctx);
                self.last_media_refresh = None;
                self.media.home.clear();
                self.media.home_note = None;
            }
            FinEffect::Toast(t) => self.show_toast(ctx, &t),
            FinEffect::ToggleAutoplay => {
                let on = !self.prefs.fin_autoplay;
                self.apply(ctx, Effect::SetFinAutoplay(on));
            }
            FinEffect::CountdownStep(d) => {
                let secs = catostv_core::prefs::cycle_countdown(self.prefs.fin_countdown, d as i32);
                if secs != self.prefs.fin_countdown {
                    self.apply(ctx, Effect::SetFinCountdown(secs));
                }
            }
            FinEffect::Close => self.shell.fin = None,
        }
    }

    /// Play `item` in mpv (full screen, resumes where it was left unless
    /// `from_start`), and report progress to the server while it plays.
    fn fin_play(&mut self, ctx: &egui::Context, a: jf::Account, item: Item, from_start: bool) {
        let device = self.media.accounts.device_id.clone();
        if self.mgr().is_running(catfyn::PLAYER_ID) {
            self.mgr().close(catfyn::PLAYER_ID);
            std::thread::sleep(Duration::from_millis(300));
        }
        let entry = match catfyn::player_entry(&device, &a, &item, from_start) {
            Ok(e) => e,
            Err(e) => return self.show_toast(ctx, &e),
        };
        let launched = self.mgr().launch(&entry);
        match launched {
            Ok(_) => {
                self.set_front(Some(catfyn::PLAYER_ID.into()));
                let (tx, rctx) = self.jobs.sender();
                let autoplay = catfyn::Autoplay {
                    enabled: self.prefs.fin_autoplay,
                    countdown: self.prefs.fin_countdown,
                };
                catfyn::spawn_reporter(
                    device,
                    a.clone(),
                    item.clone(),
                    self.home.clone(),
                    autoplay,
                    move |next| {
                        let _ = tx.send(Msg::FinPlaybackDone(next.map(|n| Box::new((a, n)))));
                        rctx.request_repaint();
                    },
                );
            }
            Err(e) => self.show_toast(ctx, e.message()),
        }
    }

    /// Refresh CatosTV Home's "Continue watching" row now and then, and
    /// soon again while the media server isn't answering.
    fn refresh_home_media(&mut self) {
        let every = if self.media.home_note.is_some() {
            Duration::from_secs(15)
        } else {
            Duration::from_secs(120)
        };
        let due = self.last_media_refresh.is_none_or(|t| t.elapsed() > every);
        if !due {
            return;
        }
        self.last_media_refresh = Some(Instant::now());
        let device = self.media.accounts.device_id.clone();
        let accounts: Vec<jf::Account> = self
            .media
            .accounts
            .home_accounts()
            .into_iter()
            .cloned()
            .collect();
        // CatTube (YouTube): the newest from the subscriptions, when it is
        // installed and signed in.
        let cattube = find_executable(catostv_core::cattube::program()).is_some();
        if accounts.is_empty() && !cattube {
            self.media.home.clear();
            self.media.home_note = None;
            return;
        }
        self.jobs.spawn(move || {
            let (mut rows, failed) = if accounts.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                catfyn::home_rows(&device, &accounts)
            };
            if cattube
                && let Ok(o) = SystemRunner.run(&catostv_core::cattube::feed_cmd())
                && o.success()
            {
                let items = catostv_core::cattube::parse_feed(&o.stdout);
                if !items.is_empty() {
                    // After Continue watching, before the libraries.
                    let at =
                        usize::from(rows.first().is_some_and(|r| r.title == "Continue watching"));
                    rows.insert(
                        at,
                        fin::Row {
                            title: catostv_core::cattube::ROW.into(),
                            items,
                            libraries: false,
                        },
                    );
                }
            }
            // Every server silent and nothing else to show: Home says why.
            let note = if rows.is_empty() && failed.len() == accounts.len() {
                fin::unreachable_note(&failed)
            } else {
                None
            };
            Msg::FinHomeMedia(rows, note)
        });
    }

    /// Open CatTube for a YouTube item on Home: a video plays (CatTube
    /// closes when it ends), the button opens YouTube's recommendations.
    fn open_cattube(&mut self, ctx: &egui::Context, item: &Item) {
        let mut argv = vec![catostv_core::cattube::BINARY.to_string()];
        argv.extend(catostv_core::cattube::open_args(item));
        let entry = AppEntry {
            id: "cattube".into(),
            name: "CatTube".into(),
            subtitle: "YouTube".into(),
            icon: "play".into(),
            accent: "red".into(),
            command: catostv_core::desktop::join_command(&argv),
            singleton: true,
            icon_path: None,
            source: AppSource::Configured,
        };
        // CatTube open already (another video, or its own list): it closes
        // and opens again with what was picked. The new one starts at once,
        // the old one finishes closing on its own (it was found "already
        // running" while it closed, and nothing opened).
        self.mgr().close(&entry.id);
        let launched = self.mgr().launch(&entry);
        match launched {
            Ok(_) => {
                self.set_front(Some(entry.id.clone()));
                self.opens(&entry.id);
            }
            Err(e) => self.show_toast(ctx, e.message()),
        }
    }

    /// Download the pictures the last frame asked for (a few at a time).
    fn fetch_fin_images(&mut self) {
        let wanted = std::mem::take(&mut *self.fin_wanted.borrow_mut());
        for url in wanted {
            if self.fin_images.contains_key(&url)
                || self.fin_fetching.contains(&url)
                || self.fin_fetching.len() >= 6
            {
                continue;
            }
            self.fin_fetching.insert(url.clone());
            let home = self.home.clone();
            self.jobs.spawn(move || {
                let path = catfyn::fetch_image(&home, &url);
                Msg::FinImage(url, path)
            });
        }
    }

    fn store_job(&mut self, id: String, remove: bool) {
        let (tx, ctx) = self.jobs.sender();
        let started = std::thread::Builder::new()
            .name("catostv-store".into())
            .spawn(move || run_store_job(tx, ctx, id, remove));
        if let Err(e) = started {
            eprintln!("catostv-shell: store job: {e}");
        }
    }

    fn check_catos_apps(&mut self, force: bool) {
        if self.shell.catos_store.checking
            || self.shell.catos_store.installing.is_some()
            || (!force
                && self
                    .catos_apps_checked_at
                    .is_some_and(|checked| checked.elapsed() < Duration::from_secs(15 * 60)))
        {
            return;
        }
        self.catos_apps_checked_at = Some(Instant::now());
        let appliance = self.appliance;
        let cattube = self
            .apps
            .iter()
            .find(|entry| CatosApp::CatTube.matches_entry(entry))
            .cloned();
        self.shell.catos_store.checking = self.jobs.try_spawn(move || {
            let mut r = SystemRunner;
            let bundled = cattube
                .as_ref()
                .and_then(|entry| catos_apps::bundled_cattube_version(&mut r, entry));
            let packages = if appliance {
                first_party::check(&mut r).map_err(|e| e.to_string())
            } else {
                Ok(vec![])
            };
            Msg::CatosAppCheck(packages, bundled)
        });
    }

    fn handle_message(&mut self, ctx: &egui::Context, msg: Msg) {
        // The Wii Remote, game controllers and catostv-ctl come in here, not
        // as input, so neither the shell's own check nor swayidle sees them:
        // they wake a dark screen and end the screensaver here. A move or OK
        // that only did that does nothing else, like a key on the screensaver.
        if let Msg::Ipc(cmd, _) = &msg
            && cmd.wakes()
            && (self.saver.is_some() || self.blank_since.is_some() || self.power.is_off())
        {
            self.saver = None;
            self.wake_display();
            self.last_input = Instant::now();
            ctx.request_repaint();
            if cmd.nav_action().is_some() {
                return;
            }
        }
        match msg {
            Msg::Ipc(ShellCommand::Wake, _) => {
                self.last_input = Instant::now();
            }
            Msg::Ipc(ShellCommand::CastPlaying, _) => {
                let player = catostv_core::playback::Source::CatTube;
                self.set_front(Some(player.app().into()));
                self.last_input = Instant::now();
            }
            // Controller navigation is queued for the next frame (it needs
            // the shell context). A press older than a moment was made
            // while an app was in front (the shell's loop was paused):
            // drop it rather than replay it into CatosTV later.
            Msg::Ipc(cmd, at) if cmd.nav_action().is_some() => {
                if at.elapsed() < Duration::from_millis(400)
                    && let Some(a) = cmd.nav_action()
                {
                    self.pending_nav.push(a);
                    ctx.request_repaint();
                }
            }
            Msg::Ipc(ShellCommand::KeyCaptured(code), at) => {
                if at.elapsed() < Duration::from_millis(400)
                    && self
                        .key_capture_deadline
                        .is_some_and(|deadline| at < deadline)
                {
                    self.last_input = Instant::now();
                    let views = self.look_around();
                    let media = self.visible_media();
                    let sctx = ShellContext {
                        apps: &views,
                        running: &self.running,
                        sys: &self.sys,
                        prefs: &self.prefs,
                        display: &self.display,
                        media: &media,
                    };
                    for effect in self.shell.on_key_captured(code, &sctx) {
                        self.apply(ctx, effect);
                    }
                }
                self.sync_key_mapper();
            }
            Msg::Ipc(ShellCommand::MappedKey(_), _) => {}
            Msg::MappedApp(id) => {
                self.saver = None;
                self.wake_display();
                self.last_input = Instant::now();
                self.leaving = None;
                lock(&self.watch).blank = None;
                match self
                    .apps
                    .iter()
                    .zip(&self.installed)
                    .find(|(app, installed)| app.id == id && **installed)
                    .map(|(app, _)| app.clone())
                {
                    Some(app) => self.launch_entry(ctx, &app),
                    None => self.show_toast(ctx, "This app is unavailable"),
                }
            }
            Msg::Ipc(ShellCommand::WiiChanged, _) => self.wii.changed(),
            Msg::Ipc(ShellCommand::WiiHand(here), _) => {
                self.hand.tell(here, self.started.elapsed().as_secs_f64());
                if !here {
                    self.hover.left();
                }
                ctx.request_repaint();
            }
            Msg::Ipc(ShellCommand::WiiButton(button, down), _) => {
                self.last_input = Instant::now();
                let over = self.under_hand();
                let views = self.look_around();
                let media = self.visible_media();
                let sctx = ShellContext {
                    apps: &views,
                    running: &self.running,
                    sys: &self.sys,
                    prefs: &self.prefs,
                    display: &self.display,
                    media: &media,
                };
                let mut effects = self.shell.on_wii_button(button, down, &sctx);
                // The test page only hears that A went down and up: pressing
                // what the hand is on, on letting go of it, is done here.
                // Beside the sheet is no button: people press A anywhere.
                if button == Button::A && self.shell.wii_watch(&self.sys) == WiiWatch::Test {
                    let pressed = self.hand_pressed.take();
                    if down {
                        self.hand_pressed = over.filter(|t| *t != Target::Outside);
                    } else if let Some(t) = pressed.filter(|_| pressed == over) {
                        effects.extend(self.shell.pointer(t, true, &sctx));
                    }
                }
                for effect in effects {
                    self.apply(ctx, effect);
                }
            }
            Msg::WiiPair(search, event) => {
                if self.wii.is_current(search) {
                    // It is in the list of devices now.
                    if matches!(event, PairEvent::Connected(_)) {
                        self.refresh_soon();
                    }
                    self.shell.on_wii_pair(event);
                }
            }
            Msg::Ipc(ShellCommand::PadCaptured, _) => {
                if let Some(code) = catostv_core::gamepad::read_captured() {
                    for e in self.shell.on_pad_captured(code) {
                        self.apply(ctx, e);
                    }
                }
            }
            Msg::Ipc(
                cmd @ (ShellCommand::VolumeUp
                | ShellCommand::VolumeDown
                | ShellCommand::Mute
                | ShellCommand::VolumeOutputs),
                _,
            ) => self.volume_key(ctx, cmd),
            Msg::Ipc(ShellCommand::Quick, _) if self.over_app.is_some() => {
                self.mapper.reset();
                self.quick_over_app();
            }
            Msg::Ipc(cmd, _) => {
                self.mapper.reset();
                self.hover.forget();
                // The splash would hide what was asked for.
                if cmd != ShellCommand::Reload {
                    self.end_launch();
                }
                // Home, the power key and the like have already taken the
                // window back to the CatosTV desktop (rc.xml).
                self.over_app = None;
                self.leaving = None;
                {
                    let mut w = lock(&self.watch);
                    (w.blank, w.over) = (None, None);
                }
                self.saver = None;
                self.wake_display();
                self.last_input = Instant::now();
                // Home (key, remote, controller Guide) from an Android app:
                // tell Android too, or the app keeps playing unseen.
                if cmd == ShellCommand::Home && self.foreground_android().is_some() {
                    self.send_android_home();
                }
                // …and Catfyn's player pauses, so the film waits for you.
                if cmd == ShellCommand::Home {
                    self.pause_catfyn_player();
                }
                for e in self.shell.handle_ipc(cmd) {
                    self.apply(ctx, e);
                }
                self.sync_key_mapper();
            }
            Msg::System(s, discovered) => self.on_snapshot(ctx, *s, discovered),
            Msg::Playback(state) => {
                self.playback_reading = false;
                if state.is_empty() {
                    self.shell.home_now_playing = false;
                }
                self.media.now_playing = state;
            }
            Msg::PlayerGone(source) => {
                self.media.now_playing.retain(|p| p.source != source);
            }
            Msg::WifiScan(r) => self.shell.on_wifi_scan(r),
            Msg::WifiConnect(ssid, r) => {
                for e in self.shell.on_wifi_connect(&ssid, r) {
                    self.apply(ctx, e);
                }
                self.refresh_soon();
            }
            // The panel, Quick settings or Settings shows the level.
            Msg::Volume(Ok(v)) => self.sys.volume = Some(v),
            Msg::BtScan(r) => self.shell.on_bt_scan(r),
            Msg::Permissions {
                app_id,
                now,
                failed,
            } => {
                for e in self.shell.on_permissions(&app_id, now, failed) {
                    self.apply(ctx, e);
                }
            }
            Msg::DebugSsh(mode, r) => {
                self.shell.debug_ssh_busy = None;
                match r {
                    // The unit finished: show the new state now rather than
                    // flicker back until the refresh reads it.
                    Ok(()) => {
                        self.sys.debug.ssh_mode = mode;
                    }
                    Err(e) => self.show_toast(ctx, &e),
                }
                self.refresh_soon();
            }
            Msg::BtPaired(mac, r) => {
                for e in self.shell.on_bt_paired(&mac, r) {
                    self.apply(ctx, e);
                }
                self.refresh_soon();
            }
            Msg::StoreResults(r) => {
                // Search results need their icons too
                // ("lots of apps don't have icons").
                if let Ok(items) = &r {
                    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
                    self.fill_store_icons(ids);
                }
                self.shell.on_store_search(r)
            }
            Msg::StoreJob(id, job) => self.shell.on_store_job(&id, job),
            Msg::StoreDone(id, r) => {
                match &r {
                    Ok(_) => self.images.clear(),
                    Err(e) => self.show_toast(ctx, e),
                }
                self.shell.on_store_done(&id, r.map(|_| ()));
                self.refresh_soon();
            }
            Msg::Apks(r) => self.shell.on_apks(r),
            Msg::AndroidOpened(pkg) => {
                if self.sys.android_restarting {
                    return;
                }
                self.end_launch();
                lock(&self.watch).android_opened = Some((pkg.clone(), Instant::now()));
                if !self.android_running.contains(&pkg) {
                    self.android_running.push(pkg.clone());
                }
                // The Android app's own id, so Recents thumbnails attach to it.
                let front = self
                    .apps
                    .iter()
                    .chain(&self.hidden_apps)
                    .find(
                        |a| matches!(&a.source, AppSource::Android { package } if *package == pkg),
                    )
                    .map_or(android::SESSION_APP_ID, |a| &a.id)
                    .to_string();
                self.set_front(Some(front.clone()));
                // The launcher has waited for the first draw and earlier
                // Home requests. Wait for its focus report without adding
                // another half second after the app is ready.
                self.show_android(&front, Duration::ZERO);
            }
            Msg::AndroidFailed(e) => {
                self.end_launch();
                self.show_toast(ctx, &e);
            }
            Msg::Lifecycle(ev, early) => {
                let by_itself = matches!(ev, LifecycleEvent::Exited { .. });
                if !(early && by_itself && self.starts_over(ev.id())) {
                    self.handle_lifecycle(ctx, ev);
                }
            }
            Msg::ApkDone(text) => {
                self.show_toast(ctx, &text);
                self.refresh_soon();
            }
            Msg::StillOpening(id, since) => {
                // Its launch screen again, unless somebody has gone on to
                // something else.
                if self.launching.is_none() && self.last_press < since && self.mgr().is_running(&id)
                {
                    self.set_front(Some(id.clone()));
                    self.opens(&id);
                }
            }
            Msg::AndroidAppsChanged => {
                // Re-read Android's apps and make Home icons for TV-only ones;
                // the usual refresh then picks up the desktop files. The first
                // fingerprint after a boot can come before Android's platform
                // service answers, so this waits like a launch does.
                let home = self.home.clone();
                self.jobs.spawn(move || {
                    let mut r = SystemRunner;
                    let mut sleep = |d: Duration| std::thread::sleep(d);
                    match android::wait_until_ready(&mut r, android::READY_TIMEOUT, &mut sleep) {
                        Ok(apps) => {
                            let made = android::ensure_icons(&mut r, &home, &apps);
                            if android::sync_tv_desktops(&home, &apps, android::is_booted()) || made
                            {
                                eprintln!("catostv: Android icons updated ({} apps)", apps.len());
                            }
                        }
                        Err(e) => eprintln!("catostv: Android apps not listed: {e}"),
                    }
                    Msg::Refresh
                });
            }
            Msg::StoreDetails(id, res) => {
                if let Ok(d) = &res {
                    for url in d.screenshots.clone() {
                        self.fetch_screenshot(url);
                    }
                    if let Some(first) = d.screenshots.first() {
                        self.fetch_store_backdrop(first.clone());
                    }
                }
                self.shell.on_store_details(&id, res);
            }
            Msg::Screenshot(url, path) => {
                self.images.forget(&path);
                self.store_shots.insert(url, path);
            }
            Msg::FinServers(v) => {
                if let Some(f) = self.shell.fin.as_mut() {
                    f.on_discovered(v);
                }
            }
            Msg::FinPlexServers(v) => {
                if let Some(f) = self.shell.fin.as_mut() {
                    f.on_discovered_for(jf::Backend::Plex, v);
                }
            }
            Msg::FinPlexPin(r) => {
                if let Some(f) = self.shell.fin.as_mut() {
                    f.on_plex_pin(r);
                }
            }
            Msg::FinPlexLinked(r) => {
                let eff = self
                    .shell
                    .fin
                    .as_mut()
                    .map(|f| f.on_plex_linked(r))
                    .unwrap_or_default();
                for e in eff {
                    self.fin_effect(ctx, e);
                }
            }
            Msg::FinLogin(r) => {
                let ok = match r {
                    Ok(a) => {
                        self.media.accounts.add(a);
                        self.save_accounts(ctx);
                        self.last_media_refresh = None;
                        Ok(())
                    }
                    Err(e) => Err(e),
                };
                if let Some(f) = self.shell.fin.as_mut() {
                    for e in f.on_login(ok) {
                        self.fin_effect(ctx, e);
                    }
                }
            }
            Msg::FinHome(user, r) => {
                let current = self
                    .media
                    .accounts
                    .active()
                    .is_some_and(|a| a.user_id == user);
                if current {
                    // Same data feeds CatosTV Home when this is the home account.
                    if let Ok(d) = &r
                        && self
                            .media
                            .accounts
                            .home()
                            .is_some_and(|h| h.user_id == user)
                    {
                        self.media.home = d.home_rows();
                    }
                    if let Some(f) = self.shell.fin.as_mut() {
                        f.on_home(r);
                    }
                }
            }
            Msg::FinLibrary(id, r) => {
                if let Some(f) = self.shell.fin.as_mut() {
                    f.on_library(&id, r);
                }
            }
            Msg::FinSeasons(id, r) => {
                let effects = self
                    .shell
                    .fin
                    .as_mut()
                    .map(|f| f.on_seasons(&id, r))
                    .unwrap_or_default();
                for e in effects {
                    self.fin_effect(ctx, e);
                }
            }
            Msg::FinEpisodes(season, r) => {
                if let Some(f) = self.shell.fin.as_mut() {
                    f.on_episodes(&season, r);
                }
            }
            Msg::FinHomeMedia(items, note) => {
                self.media.home = items;
                self.media.home_note = note;
            }
            Msg::FinImage(url, path) => {
                self.fin_fetching.remove(&url);
                self.fin_images.insert(url, path);
            }
            Msg::FilesListed(dir, r) => {
                if let Some(f) = self.shell.files.as_mut() {
                    if dir.is_empty() {
                        if let Ok(places) = r {
                            f.on_places(places);
                        }
                    } else {
                        f.on_listed(&dir, r);
                    }
                }
            }
            Msg::SearchMedia(q, items) => self.shell.on_search_media(q, items),
            Msg::FilesFailed(dir, e) => {
                self.show_toast(ctx, &e);
                self.files_effect(ctx, catostv_core::files::FilesEffect::List(dir));
            }
            Msg::FinPlaybackDone(next) => {
                if let Some(b) = next {
                    let (a, item) = *b;
                    self.fin_play(ctx, a, item, false);
                }
                self.last_media_refresh = None;
                self.refresh_home_media();
                if self
                    .shell
                    .fin
                    .as_ref()
                    .is_some_and(|f| matches!(f.screen(), Some(fin::Screen::Browse)))
                {
                    self.fin_effect(ctx, FinEffect::LoadHome);
                }
            }
            Msg::HomePictures(kind, new) => {
                self.home_bg_fetching = false;
                if let Some((k, s)) = self.home_bg.as_mut()
                    && *k == kind
                {
                    s.add(new);
                }
            }
            Msg::OwnPicture(Ok(())) => {
                self.prefs.home_background = own_picture::KEY.into();
                self.home_bg = None;
                self.save_prefs(ctx);
                let note = match self.prefs.theme {
                    prefs::Theme::Flat => "It shows with the other theme, in Settings",
                    _ => "That picture is behind Home now",
                };
                self.show_toast(ctx, note);
            }
            Msg::OwnPicture(Err(e)) => {
                eprintln!("catostv-shell: a picture for Home: {e}");
                self.show_toast(ctx, "This picture can't be read");
            }
            Msg::SaverPictures(new) => {
                self.saver_fetching = false;
                if let Some(s) = self.saver.as_mut() {
                    s.add(new);
                }
            }
            Msg::Weather(w) => {
                if let Some(w) = w {
                    self.weather = Some((w, Instant::now()));
                }
            }
            Msg::OverApp(cmd) => {
                eprintln!("catostv: over the app: {}", cmd.as_str());
                self.mapper.reset();
                lock(&self.watch).blank = None;
                self.leaving = None;
                self.leave_to_shell = false;
                if self.over_app.is_none() {
                    self.over_app = Some((
                        self.shell.page,
                        self.shell.fin.is_some() || self.shell.files.is_some(),
                    ));
                }
                if cmd == ShellCommand::Quick {
                    self.quick_over_app();
                } else {
                    self.volume_key(ctx, cmd);
                }
            }
            Msg::AndroidHome => {
                // Backed out of an Android app: an app that was open
                // underneath (shown now) goes to the background too.
                self.send_android_home();
                self.set_front(None);
                self.shell.go_home();
            }
            Msg::AndroidDidNotStart(pkg) => {
                self.end_launch();
                self.set_front(None);
                self.shell.go_home();
                let name = self
                    .apps
                    .iter()
                    .chain(&self.hidden_apps)
                    .find(
                        |a| matches!(&a.source, AppSource::Android { package } if *package == pkg),
                    )
                    .map_or(pkg.clone(), |a| a.name.clone());
                self.show_toast(ctx, &format!("{name} didn't start. Try again"));
            }
            Msg::KdeNamed(ok) => self.kde_named = ok,
            Msg::UpdateCheck(r) => {
                self.sys.updates.checking = false;
                self.sys.updates.check = Some(r);
            }
            Msg::AppUpdateCheck(result) => {
                self.sys.updates.apps_checking = false;
                self.sys.updates.apps_check = Some(result);
            }
            Msg::CatosAppCheck(result, bundled) => {
                let store = &mut self.shell.catos_store;
                store.checking = false;
                store.bundled_cattube = bundled;
                store.check_failed = result.is_err();
                store.packages = result.unwrap_or_else(|error| {
                    eprintln!("catostv-shell: CatosTV app packages: {error}");
                    vec![]
                });
            }
            Msg::CatosAppInstalled(result) => {
                self.shell.catos_store.installing = None;
                match result {
                    Ok(()) => {
                        self.shell.catos_store.packages.clear();
                        self.refresh_soon();
                        self.show_toast(ctx, "App package installed");
                        self.check_catos_apps(true);
                    }
                    Err(error) => {
                        eprintln!("catostv-shell: CatosTV app install: {error}");
                        self.show_toast(ctx, "Could not install the app package");
                    }
                }
            }
            Msg::AppUpdatesDone(result) => {
                self.sys.updates.apps_installing = false;
                let text = match result {
                    Ok(()) => {
                        self.sys.updates.apps_check = None;
                        self.apply(ctx, Effect::CheckAppUpdates);
                        "Store apps are up to date".to_string()
                    }
                    Err(error) => error,
                };
                self.sys.updates.apps_result = Some(text.clone());
                self.show_toast(ctx, &text);
            }
            Msg::LeftApp => {
                if self.foreground_android().is_some() {
                    self.send_android_home();
                }
                self.pause_catfyn_player();
                self.shell.go_home();
            }
            Msg::AppShown => {
                self.launching = None;
                self.launch_end = None;
            }
            Msg::OpensAnother(id) => {
                self.set_front(Some(id.clone()));
                self.opens(&id);
            }
            Msg::AppWindowGone(id) => {
                if self.launching.as_ref().is_some_and(|(l, _)| *l == id) {
                    self.launching = None;
                }
                if self.launch_end.as_ref().is_some_and(|(l, _)| *l == id) {
                    self.launch_end = None;
                }
                if self.front().as_ref() == Some(&id) {
                    self.set_front(None);
                    self.shell.go_home();
                }
            }
            Msg::Usage(usage) => self.running.usage = usage,
            Msg::Thumb(place, shot, blur) => {
                // Same file names alternate: drop the old pictures first.
                if let Some((s, b)) = self.thumbs.insert(place, (shot.clone(), blur.clone())) {
                    self.images.forget(&s);
                    self.images.forget(&b);
                }
                self.images.forget(&shot);
                self.images.forget(&blur);
            }
            Msg::GameStays(name) => {
                self.prefs.set_larger(&name, false);
                self.save_prefs(ctx);
                // (It shows when CatosTV does: in Quick settings, say.)
                self.show_toast(ctx, "This game can't be enlarged from here. Choose full screen in its own settings.");
            }
            Msg::AndroidHung(pkg) => {
                let name = self
                    .apps
                    .iter()
                    .chain(&self.hidden_apps)
                    .find(
                        |a| matches!(&a.source, AppSource::Android { package } if *package == pkg),
                    )
                    .map_or(pkg.clone(), |a| a.name.clone());
                // The app CatosTV opened last is gone: CatosTV takes over
                // again rather than leaving whatever Android shows next.
                let ours = android::read_launched().is_some_and(|l| l.package == pkg);
                if ours && self.front().is_some() {
                    let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                    hide_android_window();
                    self.set_front(None);
                    self.shell.go_home();
                }
                self.show_toast(
                    ctx,
                    &format!("{name} stopped responding and was closed. Open it again"),
                );
            }
            Msg::AndroidRemoved(pkg, name) => {
                // Its tile goes now, not on Android's next app list.
                self.discovered.retain(
                    |a| !matches!(&a.source, AppSource::Android { package } if *package == pkg),
                );
                self.rebuild_apps();
                self.refresh_soon();
                self.show_toast(ctx, &format!("{name} removed"));
            }
            Msg::AndroidStuck => {
                if self.sys.android_restarting {
                    return;
                }
                if self.foreground_android().is_some() {
                    let _ = compositor::show_shell_workspace(&mut SystemRunner, true);
                    hide_android_window();
                    self.set_front(None);
                    self.shell.go_home();
                }
                self.show_toast(ctx, "Android stopped opening apps. Restarting it");
                self.jobs.spawn(|| {
                    let mut sleep = |d: Duration| std::thread::sleep(d);
                    match android::stop_stale_session(&mut SystemRunner, &mut sleep) {
                        Ok(()) => Msg::AndroidRestarted,
                        Err(e) => Msg::Toast(e.to_string()),
                    }
                });
            }
            Msg::AndroidRestarted => {
                if self.sys.android_restarting {
                    return;
                }
                self.sys.android.session = false;
                self.android_started = false;
                self.ensure_android_session(ctx, true);
            }
            Msg::AndroidRestartDone(result) => {
                self.sys.android_restarting = false;
                self.sys.android.session = false;
                self.android_started = false;
                match result {
                    Ok(()) => {
                        self.mgr().close(android::SESSION_APP_ID);
                        if self.ensure_android_session(ctx, false) {
                            self.android(ctx, AndroidTask::InstallAurora);
                        }
                    }
                    Err(error) => self.show_toast(
                        ctx,
                        &catostv::i18n::tr("Could not restart Android: %1").replace("%1", &error),
                    ),
                }
                self.refresh_soon();
            }
            Msg::AndroidDisplayChanged(package, outputs) => {
                if self.foreground_android().is_some() {
                    self.sys.outputs = outputs;
                    self.android(ctx, AndroidTask::Launch(package));
                }
            }
            Msg::AndroidRetry(task, result) => {
                self.sys.android_restarting = false;
                match result {
                    Ok(()) => {
                        self.sys.android.session = false;
                        self.android_started = false;
                        self.android_running.clear();
                        self.mgr().close(android::SESSION_APP_ID);
                        self.android(ctx, task);
                    }
                    Err(error) => {
                        self.end_launch();
                        self.show_toast(ctx, &format!("Could not restart Android: {error}"));
                    }
                }
                self.refresh_soon();
            }
            Msg::AndroidNoWindow(name) => {
                self.end_launch();
                self.set_front(None);
                self.shell.go_home();
                self.show_toast(
                    ctx,
                    &catostv::i18n::tr("Android didn't show %1. Try opening it again")
                        .replace("%1", &name),
                );
            }
            Msg::AndroidScreenRestart => {
                self.set_front(None);
                self.shell.go_home();
                self.show_toast(
                    ctx,
                    "Android's screen service restarted. Open the app again",
                );
            }
            Msg::ModeFailed(e) => {
                self.show_toast(ctx, &e);
                for eff in self.shell.on_display_timeout() {
                    self.apply(ctx, eff);
                }
            }
            Msg::Volume(Err(e)) | Msg::Toast(e) => self.show_toast(ctx, &e),
            Msg::Refresh => self.refresh_soon(),
            Msg::VpnDone(r) => {
                for e in self.shell.on_vpn_done(r) {
                    self.apply(ctx, e);
                }
                self.refresh_soon();
            }
            Msg::VpnFiles(files) => self.shell.on_vpn_files(files),
            Msg::HiddenPinChecked(ticket, result) => {
                let passed = matches!(result, Ok(true));
                let wait = if result.is_ok() {
                    self.pin_attempts.record(passed, Instant::now())
                } else {
                    0
                };
                match result {
                    Ok(true) => {
                        for effect in self.shell.on_hidden_pin_granted(ticket) {
                            self.apply(ctx, effect);
                        }
                    }
                    Ok(false) => self.shell.on_hidden_pin_error(
                        ticket,
                        if wait > 0 {
                            catostv::i18n::tr("Try again in %1 seconds")
                                .replace("%1", &wait.to_string())
                        } else {
                            catostv::i18n::tr("Incorrect PIN")
                        },
                        false,
                    ),
                    Err(message) => self.shell.on_hidden_pin_error(ticket, message, false),
                }
            }
            Msg::HiddenPinCreated(ticket, result) => {
                if self.shell.hidden_pin_pending(ticket) {
                    match result {
                        Ok(hash) => {
                            let mut prefs = self.prefs.clone();
                            prefs.hidden_pin_hash = Some(hash);
                            if self.save_hidden_prefs(ctx, prefs) {
                                for effect in self.shell.on_hidden_pin_granted(ticket) {
                                    self.apply(ctx, effect);
                                }
                            } else {
                                self.shell.on_hidden_pin_error(
                                    ticket,
                                    catostv::i18n::tr("Could not save PIN"),
                                    true,
                                );
                            }
                        }
                        Err(message) => self.shell.on_hidden_pin_error(ticket, message, true),
                    }
                }
            }
            Msg::Nothing => {}
        }
    }

    /// A new install state and what is on the disk, from the progress poll or
    /// a refresh.
    fn follow_install(
        &mut self,
        ctx: &egui::Context,
        now: Option<InstallState>,
        versions: catostv_core::updates::Versions,
    ) {
        use catostv_core::updates::{state_is_since, word_about};
        // (It takes a moment to begin, if it can.)
        if self.update_asked.is_some_and(|asked| {
            !state_is_since(asked) && asked.elapsed().is_ok_and(|t| t < Duration::from_secs(15))
        }) {
            return;
        }
        let words = match &now {
            _ if !matches!(self.sys.updates.install, Some(InstallState::Running(..))) => None,
            Some(InstallState::Ready(v)) => {
                Some(("CatosTV %1 is ready. The next restart brings it", v.clone()))
            }
            Some(InstallState::Failed(..)) => {
                Some(("The update didn't work · Settings → Updates", String::new()))
            }
            _ => None,
        };
        let words = words.or_else(|| {
            let told = env::state_dir().join("version-told");
            self.appliance
                .then(|| word_about(env::version(), &versions, &told))?
        });
        if let Some((text, v)) = words {
            self.show_toast(ctx, &catostv::i18n::tr(text).replace("%1", &v));
        }
        self.sys.updates.install = now;
        self.sys.updates.versions = versions;
    }

    fn on_snapshot(
        &mut self,
        ctx: &egui::Context,
        mut s: SystemSnapshot,
        discovered: Vec<AppEntry>,
    ) {
        self.refreshing = false;
        s.android_restarting = self.sys.android_restarting;
        // Phones should see "CatosTV", not the hostname (KDE Connect's
        // default). Tried each refresh until the daemon answers.
        if !self.kde_named && self.appliance {
            self.kde_named = true;
            self.jobs.spawn(|| {
                Msg::KdeNamed(kdeconnect::set_name(&mut SystemRunner, "CatosTV").is_ok())
            });
        }
        // The last update check lives here, not in the snapshot.
        let (install, versions) = (s.updates.install.take(), s.updates.versions.clone());
        self.follow_install(ctx, install, versions);
        s.updates = self.sys.updates.clone();
        let first = std::mem::take(&mut self.first_snapshot);
        let primary = &self.display.primary;
        if self.appliance
            && s.outputs.iter().any(|o| o.enabled && o.name == *primary)
            && (first
                || !self
                    .sys
                    .outputs
                    .iter()
                    .any(|o| o.enabled && o.name == *primary))
        {
            self.pending_video_output = true;
        }
        // (For a game it is another one on purpose: `desk::Screen::zooms`.)
        let zoomed = self.zoomed.load(std::sync::atomic::Ordering::Relaxed);
        if !first && self.appliance && self.pending_scale.is_none() && !zoomed {
            // A TV connected or switched to 4K later still gets its size, and
            // one that was away (off, or another input) its mode.
            let (prefs, weak) = (self.display.clone(), s.weak_graphics);
            let outputs = s.outputs.clone();
            let was_here = |o: &display::Output| {
                let mut before = self.sys.outputs.iter();
                before.any(|b| b.enabled && b.name == o.name)
            };
            let returned = outputs.iter().any(|o| o.enabled && !was_here(o));
            if returned && self.confirm_deadline.is_none() {
                self.job(move |r| display::apply_prefs(r, &prefs, &outputs, weak));
            } else if outputs.iter().any(|o| {
                o.enabled
                    && !(prefs.output == o.name && prefs.scale.is_some())
                    && display::default_scale(o).is_some_and(|d| (o.scale - d).abs() > 0.001)
            }) {
                self.job(move |r| display::apply_default_scale(r, &prefs, &outputs));
            }
        }
        if first && self.appliance {
            // Re-apply the saved display mode/scale.
            let (prefs, weak) = (self.display.clone(), s.weak_graphics);
            let outputs = s.outputs.clone();
            self.jobs.spawn(move || {
                if let Err(e) = display::apply_prefs(&mut SystemRunner, &prefs, &outputs, weak) {
                    eprintln!("catostv-shell: display prefs: {e}");
                }
                Msg::Nothing
            });
        }
        // Store icons for the curated catalogue, installed apps and the
        // current search results (retried each refresh: the appstream cache
        // may arrive after the first search).
        let ids: Vec<String> = flatpak::CURATED
            .iter()
            .map(|c| c.id.to_string())
            .chain(s.flatpaks.iter().map(|f| f.id.clone()))
            .chain(
                self.shell
                    .store_results
                    .items()
                    .iter()
                    .map(|i| i.id.clone()),
            )
            .collect();
        self.fill_store_icons(ids);
        // Rebuilt on every refresh (cheap PATH lookups), so an app installed
        // or removed outside CatosTV appears/disappears within one refresh.
        self.discovered = discovered;
        self.rebuild_apps();
        // The green dots follow Android's own list of open apps
        // (android-watch, every second), plus the app in front (just opened,
        // before that list catches up). Apps Android closed lose their dot;
        // the dots are cleared only when that list is empty and Android's
        // session reports stopped, one failed status check used to wipe them.
        let tasks = android::read_tasks();
        if !tasks.is_empty() {
            let front = self.foreground_android().flatten();
            self.android_running = tasks
                .into_iter()
                .filter(|p| !android::is_android_home(p))
                .collect();
            if let Some(f) = front
                && !self.android_running.contains(&f)
            {
                self.android_running.push(f);
            }
        } else if !s.android.session {
            self.android_running.clear();
        }
        // The sound goes to the TV, to headphones that connect, or where the
        // user wants it.
        let chosen = self.prefs.sound_output.as_deref();
        if self.appliance
            && let Some(sink) = audio::route_on_change(&self.sys.sinks, &s.sinks, chosen)
        {
            let sink = sink.clone();
            eprintln!("catostv: the sound goes to {}", sink.key());
            s.sinks
                .iter_mut()
                .for_each(|x| x.is_default = x.id == sink.id);
            self.jobs.spawn(move || {
                // WirePlumber may be switching the card over at this moment.
                if sink.through.is_some() {
                    std::thread::sleep(Duration::from_secs(1));
                }
                match audio::bring_to(&mut SystemRunner, &sink) {
                    Ok(()) => Msg::Refresh,
                    Err(e) => {
                        eprintln!("catostv-shell: sound output: {e}");
                        Msg::Nothing
                    }
                }
            });
        }
        // The network just came up (Ethernet takes a while at boot): ask the
        // media servers again now, not at the next regular refresh.
        let online = |s: &SystemSnapshot| s.net.as_ref().is_some_and(|n| n.online);
        if online(&s) && !online(&self.sys) {
            self.last_media_refresh = None;
            self.updates_checked_at = None;
            self.catos_apps_checked_at = None;
        }
        let hidden_apps = std::mem::take(&mut self.sys.hidden_apps);
        let wii = std::mem::take(&mut self.sys.wii);
        self.sys = s;
        self.sys.hidden_apps = hidden_apps;
        self.sys.wii = wii;
        self.autostart_android(ctx);
        self.refresh_home_media();
        // A phone asking to pair gets a pop-up right away.
        {
            let views = self.look_around();
            let media = self.visible_media();
            let sctx = ShellContext {
                apps: &views,
                running: &self.running,
                sys: &self.sys,
                prefs: &self.prefs,
                display: &self.display,
                media: &media,
            };
            self.shell.on_kde_requests(&sctx);
            self.shell.settle_store_log(&sctx);
        }
        ctx.request_repaint();
    }

    fn handle_lifecycle(&mut self, ctx: &egui::Context, ev: LifecycleEvent) {
        eprintln!("catostv: app lifecycle {ev:?}");
        let id = ev.id().to_string();
        if let Some(service) = self.pending_forget.remove(&id) {
            self.forget_website(ctx, &service);
        }
        // The app ended: its launch screen too (its window may never have
        // been noticed).
        if self.launching.as_ref().is_some_and(|(l, _)| *l == id) {
            self.launching = None;
        }
        if self.launch_end.as_ref().is_some_and(|(l, _)| *l == id) {
            self.launch_end = None;
        }
        let name = self
            .apps
            .iter()
            .chain(&self.hidden_apps)
            .find(|a| a.id == id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| id.clone());
        match ev {
            LifecycleEvent::Closed { .. } if self.pending_restart.remove(&id) => {
                if let Some(i) = self.apps.iter().position(|a| a.id == id) {
                    self.launch(ctx, i);
                }
            }
            LifecycleEvent::Crashed { reason, .. } => {
                self.show_toast(ctx, &format!("{name} closed unexpectedly ({reason})"));
                self.return_to_foreground_exit(&id);
            }
            _ => self.return_to_foreground_exit(&id),
        }
        // Android itself stopped (or crashed) while an Android app was in
        // front: come back to CatosTV instead of revealing whatever other app
        // is still on the app desktop.
        if id == android::SESSION_APP_ID && self.foreground_android().is_some() {
            self.set_front(None);
            self.android_running.clear();
            self.return_to_shell();
        }
    }

    /// Steam has ended in the middle of its start. If that was its own mistake
    /// ([`steam::met_itself`]) it is started once more, and its picture stays
    /// if it was there.
    fn starts_over(&mut self, id: &str) -> bool {
        let app = self.entry(id).cloned();
        let Some(app) = app.filter(|app| steam::met_itself(app, &self.home)) else {
            return false;
        };
        let launched = self.start_program(&app);
        if !matches!(launched, Ok(LaunchResult::Started)) {
            return false;
        }
        eprintln!("catostv: {id} took itself for another one; starting it again");
        let new = Started::new(id, Instant::now(), Start::First).again();
        let hidden = |id: &str| self.hidden_apps.iter().any(|a| a.id == id);
        let mut w = lock(&self.watch);
        w.starting.add(new, hidden);
        true
    }

    /// Switch back to CatosTV only when the app that was in front ended, so a
    /// background app exiting never yanks the user out of what they watch.
    fn return_to_foreground_exit(&mut self, id: &str) {
        if self.front().as_deref() == Some(id) {
            self.set_front(None);
            self.return_to_shell();
        }
    }

    /// A Store screenshot from the cache, or download it in the background.
    /// The app page's backdrop: its first screenshot, blurred
    /// (`<url>#blur` in `store_shots`).
    fn fetch_store_backdrop(&mut self, url: String) {
        let key = format!("{url}#blur");
        if self.store_shots.contains_key(&key) {
            return;
        }
        let path = flatpak::screenshot_cache_path(&self.home, &key);
        if path.is_file() {
            self.store_shots
                .insert(key, path.to_string_lossy().into_owned());
            return;
        }
        let src = flatpak::screenshot_cache_path(&self.home, &url);
        self.jobs.spawn(move || {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            // Its own download (the screenshot row may be fetching the
            // same picture into its own partial file right now).
            let picture = if src.is_file() {
                src
            } else {
                let tmp = path.with_extension("src.part");
                let ok = flatpak::screenshot_cmd(&url, &tmp)
                    .is_ok_and(|cmd| SystemRunner.run(&cmd).is_ok_and(|o| o.success()));
                if !ok {
                    let _ = std::fs::remove_file(&tmp);
                    return Msg::Nothing;
                }
                tmp
            };
            let tmp = path.with_extension("part.png");
            let made =
                catfyn::blur_into(&picture, &tmp).is_some() && std::fs::rename(&tmp, &path).is_ok();
            if picture.extension().is_some_and(|e| e == "part") {
                let _ = std::fs::remove_file(&picture);
            }
            if made {
                Msg::Screenshot(key, path.to_string_lossy().into_owned())
            } else {
                let _ = std::fs::remove_file(&tmp);
                Msg::Nothing
            }
        });
    }

    fn fetch_screenshot(&mut self, url: String) {
        if self.store_shots.contains_key(&url) {
            return;
        }
        let path = flatpak::screenshot_cache_path(&self.home, &url);
        if path.is_file() {
            self.store_shots
                .insert(url, path.to_string_lossy().into_owned());
            return;
        }
        self.jobs.spawn(move || {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let tmp = path.with_extension("part");
            let ok = flatpak::screenshot_cmd(&url, &tmp)
                .is_ok_and(|cmd| SystemRunner.run(&cmd).is_ok_and(|o| o.success()))
                && std::fs::rename(&tmp, &path).is_ok();
            if ok {
                Msg::Screenshot(url, path.to_string_lossy().into_owned())
            } else {
                let _ = std::fs::remove_file(&tmp);
                Msg::Nothing
            }
        });
    }

    /// Store icons (Flathub appstream cache) for `ids` not looked up yet.
    fn fill_store_icons(&mut self, ids: Vec<String>) {
        for id in ids {
            if !self.store_icons.contains_key(&id)
                && let Some(p) = flatpak::store_icon_path(&self.home, &id)
            {
                self.store_icons.insert(id, p.display().to_string());
            }
        }
    }

    fn mgr(&self) -> MutexGuard<'_, AppManager> {
        lock(&self.manager)
    }

    fn busy(&self) -> bool {
        self.sys.android_setup.as_ref().is_some_and(|s| s.running())
            || self.sys.android_repairing
            || self.sys.android_restarting
            || self.shell.bt_busy.is_some()
            || self.shell.vpn_busy.is_some()
            || self.shell.debug_ssh_busy.is_some()
            || !self.shell.store_jobs.is_empty()
            || self.sys.updates.apps_installing
            || self.bluetooth_on_screen()
    }

    /// Quick settings or Settings → Bluetooth / Audio is open: a device
    /// that connects shows up within a couple of seconds.
    fn bluetooth_on_screen(&self) -> bool {
        use catostv_core::settings::Category;
        matches!(
            self.shell.overlay(),
            Some(
                catostv_core::shell::Overlay::Quick { .. }
                    | catostv_core::shell::Overlay::QuickBluetooth { .. }
            )
        ) || (self.shell.page == Page::Settings
            && matches!(
                self.shell.current_category(),
                Category::Bluetooth | Category::Sound
            ))
    }

    /// Something on screen is animating (spinners, search radar).
    fn animating(&self) -> bool {
        use catostv_core::installer::Scan;
        let s = &self.shell;
        (s.overlay().is_some()
            && (matches!(s.bt_scan, Scan::Busy)
                || matches!(s.wifi_scan, Scan::Busy)
                || s.wifi_connecting.is_some()
                || matches!(s.apks, Scan::Busy)))
            || matches!(s.store_results, Scan::Busy)
            || (s.page == Page::Store
                && (s.catos_store.checking || s.catos_store.installing.is_some()))
    }
}

impl eframe::App for ShellApp {
    // The window is transparent: every screen paints its own backdrop,
    // and over an app only the panel is drawn.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    /// Runs every frame while the shell is visible. While its window is on
    /// the hidden desktop it may not run at all (no frame callbacks), which
    /// is why app exits are handled by the app watcher thread.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        for msg in self.jobs.drain() {
            self.handle_message(ctx, msg);
        }
        if self.wii.catch_up(&mut self.sys) {
            self.refresh_soon();
        }
        if self.appliance
            && self.started.elapsed() >= Duration::from_secs(30)
            && self
                .updates_checked_at
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(6 * 60 * 60))
        {
            self.apply(ctx, Effect::CheckUpdates);
            self.apply(ctx, Effect::CheckAppUpdates);
        }
        // Announce an available update once, when it will not cover playback.
        if self.appliance
            && self.front().is_none()
            && self.toast.is_none()
            && self.saver.is_none()
            && !self.sys.updates.checking
            && !self.sys.updates.apps_checking
        {
            let mut available = Vec::new();
            let system = self.sys.updates.news();
            available.extend(system.map(|m| format!("CatosTV {}", m.version)));
            if let Some(Ok(apps)) = &self.sys.updates.apps_check {
                available.extend(
                    apps.iter()
                        .map(|app| format!("{} {}", app.name, app.version)),
                );
            }
            let key = available.join(";");
            if !key.is_empty() && key != self.update_notice {
                self.update_notice = key;
                let system = self.sys.updates.news().is_some();
                let apps = !self.sys.updates.app_updates().is_empty();
                let notice = match (system, apps) {
                    (true, true) => "Updates available · Settings and Store",
                    (true, false) => "System update available · Settings → Updates",
                    _ => "App updates available · Store → Updates",
                };
                self.show_toast(ctx, notice);
            }
        }
        if self.shell.page == Page::Home {
            if !self.playback_reading
                && self
                    .playback_at
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
            {
                self.playback_reading = true;
                self.playback_at = Some(Instant::now());
                self.jobs
                    .spawn(|| Msg::Playback(catostv_core::playback::read(&env::runtime_dir())));
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        let every = if self.busy() {
            FAST_REFRESH_SECS
        } else {
            REFRESH_SECS
        };
        let due = self
            .last_refresh
            .is_none_or(|t| t.elapsed().as_secs_f64() > every);
        // (One that is asked for while another runs comes after it.)
        if due && !self.refreshing {
            self.last_refresh = Some(Instant::now());
            self.refresh_system();
        }
        if self
            .pending_scale
            .as_ref()
            .is_some_and(|(_, _, at)| Instant::now() >= *at)
            && let Some((output, scale, _)) = self.pending_scale.take()
        {
            self.job(move |r| display::set_scale(r, &output, scale));
        }
        if std::mem::take(&mut self.pending_video_output) && self.appliance {
            let config = compositor::config_path(&self.home);
            let connector = self.display.primary.clone();
            self.job(move |r| compositor::set_tv_output(r, &config, &connector));
        }
        if let Some(d) = self.confirm_deadline
            && Instant::now() >= d
        {
            self.confirm_deadline = None;
            for e in self.shell.on_display_timeout() {
                self.apply(ctx, e);
            }
        }
        if let Some(deadline) = self.key_capture_deadline {
            let now = Instant::now();
            if now >= deadline {
                self.key_capture_deadline = None;
                for effect in self.shell.on_key_capture_timeout() {
                    self.apply(ctx, effect);
                }
            } else {
                if let Err(e) = self.key_capture.sync(true) {
                    eprintln!("catostv-shell: remote key capture: {e}");
                }
                let refresh = self.key_capture.next_refresh().unwrap_or(deadline);
                ctx.request_repaint_after(deadline.min(refresh).saturating_duration_since(now));
            }
        }
        // (The compositor gives it its size back after a game by itself.)
        let zoomed = self.zoomed.load(std::sync::atomic::Ordering::Relaxed)
            || self.zoomed_at.is_some_and(|t| t.elapsed() < ZOOM_ENDS);
        if self.appliance
            && !zoomed
            && refit_full_screen(
                ctx,
                &mut self.refit_at,
                &mut self.refits,
                &mut self.refit_screen,
            )
            && self.started.elapsed() < Duration::from_secs(600)
        {
            // labwc only puts a window on a screen when it opens: one that
            // opened before the TV showed up (a cold boot) never becomes full
            // screen. Open it again, once per session.
            let flag = env::runtime_dir().join("catostv-refit-restart");
            if !flag.exists() && std::fs::write(&flag, "").is_ok() {
                eprintln!("catostv: still not full screen; restarting the interface");
                self.apply(ctx, Effect::RestartShell);
            }
        }
        // App exits have their own watcher; the visible clock needs one tick.
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        let focused = keys::window_focused(&ctx);
        if !focused && self.was_focused {
            self.mapper.reset();
        }
        // Over an app, the keys belong to CatosTV: if the app still has
        // them a moment later, ask for them again.
        if self.over_app.is_some() && self.leaving.is_none() && !focused {
            let since = *self.over_app_unfocused.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_millis(300) {
                eprintln!("catostv: over the app without the keys; taking them back");
                self.over_app_unfocused = Some(Instant::now());
                let appliance = self.appliance;
                self.jobs.spawn(move || {
                    let _ = compositor::shell_over_app(&mut SystemRunner, appliance);
                    Msg::Nothing
                });
            }
            ctx.request_repaint();
        } else {
            self.over_app_unfocused = None;
        }
        // Back from an app (no frames while it was in front): the idle
        // time starts now.
        let paused = lock(&self.watch)
            .last_frame
            .is_some_and(|t| t.elapsed() > Duration::from_secs(2));
        if focused && !self.was_focused || paused {
            self.last_input = Instant::now();
        }
        // The window has the keys again (Home, or over the app): show
        // something again. Also when it never lost them (no app came).
        {
            let mut w = lock(&self.watch);
            if focused
                && (!self.was_focused
                    || w.blank
                        .is_some_and(|t| t.elapsed() > Duration::from_millis(1500)))
                && self.leaving.is_none()
            {
                w.blank = None;
            }
        }
        self.was_focused = focused;

        // Just woke from Sleep: the waking key (and any pressed while the
        // screen comes back) must not act, it used to land on Quick
        // settings' "Sleep" and put the TV straight back to sleep.
        let mono = self.started.elapsed().as_secs_f64();
        if let Some(boot) = power::boot_seconds()
            && self.wake.observe(boot, mono)
        {
            eprintln!("catostv: woke from sleep");
            self.mapper.reset();
            // The TV's DP-to-HDMI chip can come back with a blue tint;
            // a full mode set puts its colours right.
            if self.appliance {
                self.jobs.spawn(|| {
                    if let Err(e) = catostv_core::display::reset_modes(
                        &mut SystemRunner,
                        Duration::from_secs(1),
                    ) {
                        eprintln!("catostv: could not reset the screen after waking: {e}");
                    }
                    Msg::Nothing
                });
            }
        }
        let quiet = self.wake.input_blocked(mono);
        let events = keys::collect(&ctx);
        let actions = if quiet {
            Vec::new()
        } else {
            self.mapper
                .map(&events, keys::now(&ctx), self.shell.text_mode())
        };
        let mut actions = actions;
        if !actions.is_empty() || !self.pending_nav.is_empty() {
            self.keep_volume_panel();
        }
        let mut p = self.pointer.collect(&ctx);
        self.pointer_at = p.moved_to.or(self.pointer_at);
        let by_hand = self.hand.moves_pointer(mono);
        if by_hand {
            self.pointer.hide(&ctx);
        }
        if self.mouse.takes(&p, by_hand) {
            let _ = Control::Mouse.send();
        }
        if self.shell.volume.is_some() {
            let over = self
                .pointer_at
                .and_then(|at| view::hit_test(&self.hits, at));
            if p.wheel != 0 {
                self.leave_volume(over);
            }
            // It stays while somebody points at it.
            if (p.moves || p.click.is_some()) && matches!(over, Some(Target::Volume(_))) {
                self.keep_volume_panel();
            }
        }
        if quiet {
            p = Default::default();
            self.pending_nav.clear();
        }
        let keys = actions.len() + self.pending_nav.len();
        let level = self.take_along(&p, by_hand, &mut actions);
        self.by = if actions.len() + self.pending_nav.len() > keys || p.wheel != 0 {
            By::Taking
        } else if keys > 0 || p.back {
            By::Arrows
        } else {
            self.by
        };
        if self.saver.is_some() {
            // Nobody points at what is behind it.
            p.moved_to = None;
            p.moves = p.moves && self.put_down.is_back(Instant::now());
            if !p.moves {
                self.pointer.hide(&ctx);
            }
        }
        let pressed = !actions.is_empty()
            || !self.pending_nav.is_empty()
            || p.click.is_some()
            || p.back
            || p.wheel != 0
            || p.drag.is_some();
        if pressed {
            self.last_press = Instant::now();
        }
        let touched = pressed
            || p.moves
            // The display is on again already.
            || p.stirs && self.blank_since.is_some();
        if touched || !focused || self.over_app.is_some() {
            self.last_input = Instant::now();
        }
        if (!focused || self.over_app.is_some())
            && (self.blank_since.is_some() || self.power.is_off())
        {
            // An app or a cast took the screen: the display has to be on.
            self.saver = None;
            self.wake_display();
        }
        // Any key on the screensaver: back to Home, and that is all it does.
        if touched && self.saver.take().is_some() {
            self.wake_display();
            actions.clear();
            self.pending_nav.clear();
            p = Default::default();
            self.shell.go_home();
        }
        // Something else has lit the display: swayidle does when a film starts
        // to play behind CatosTV, and a TV that is plugged in again is on. Or
        // an app has had the screen.
        if self.blank_since.is_some()
            && (paused || self.power.lit_by_others() || lock(&self.watch).dark != Dark::Yes)
        {
            self.saver = None;
            self.wake_display();
            self.last_input = Instant::now();
        }
        self.follow_opening();
        if self.launching.is_some() {
            actions.append(&mut self.pending_nav);
            if std::mem::take(&mut p.back) {
                actions.push(Action::Back);
            }
            (p.click, p.wheel) = (None, 0);
            if while_opening(&mut actions) {
                self.end_launch();
            }
        }
        if self.saver_due() {
            self.start_saver();
        }
        if self.blank_due() {
            self.start_blank();
        }
        // The slideshow runs for as long as the TV is idle, like other TVs'
        // screensavers; only with the screensaver off does the screen go dark.
        // Black first; two seconds later the display itself goes off.
        if let Some(t) = self.blank_since
            && !self.power.is_off()
        {
            if t.elapsed() >= Duration::from_secs(2) {
                self.power.off();
            } else {
                ctx.request_repaint_after(Duration::from_millis(2100) - t.elapsed());
            }
        }
        let mut effects = Vec::new();
        {
            let views = self.look_around();
            let media = self.visible_media();
            let sctx = ShellContext {
                apps: &views,
                running: &self.running,
                sys: &self.sys,
                prefs: &self.prefs,
                display: &self.display,
                media: &media,
            };
            let nav = std::mem::take(&mut self.pending_nav);
            let pressed = !actions.is_empty()
                || !nav.is_empty()
                || p.click.is_some()
                || p.back
                || p.wheel != 0;
            for action in actions.into_iter().chain(nav) {
                effects.extend(self.shell.handle(action, &sctx));
            }
            // Mouse: click = focus + OK, right click = Back, wheel =
            // Up/Down. Moving the mouse no longer moves the focus: resting
            // the pointer over a list made it scroll by itself.
            // Hit rects are from the previous frame.
            // The pointer moving onto something focuses it (a tab shows its
            // page once the pointer stays), as in the rest of CatosTV a click
            // is OK on it.
            let now = Instant::now();
            if let Some(pos) = p.moved_to {
                let over = view::hit_test(&self.hits, pos).map(Target::whole);
                let settled = ctx.input(|i| i.time) > 1.5;
                if let Some(t) = self.hover.moved(pos, over, settled) {
                    if self.shell.turns_page(t) {
                        self.hover.wait(now);
                    } else {
                        self.by = By::Pointing;
                        effects.extend(self.shell.pointer(t, false, &sctx));
                    }
                    // The remote ticks when the hand comes onto a button
                    // (the service knows whether it should).
                    if self.hand.is_here() && self.is_button(t) {
                        let _ = Control::Hover(None).send();
                    }
                }
            }
            if let Some(t) = self.hover.stayed(now) {
                effects.extend(self.shell.pointer(t, false, &sctx));
            }
            if pressed {
                self.hover.forget();
            }
            if let Some(due) = self.hover.due() {
                ctx.request_repaint_after(due.saturating_duration_since(now));
            }
            let clicked = p.click.and_then(|pos| view::hit_test(&self.hits, pos));
            for (t, chosen) in clicked.map(|t| (t, true)).into_iter().chain(level) {
                self.by = By::Pointing;
                effects.extend(self.shell.pointer(t, chosen, &sctx));
            }
            if p.back {
                effects.extend(self.shell.handle(Action::Back, &sctx));
            }
            let (n, action) = if p.wheel > 0 {
                (p.wheel, Action::Up)
            } else {
                (-p.wheel, Action::Down)
            };
            for _ in 0..n.min(5) {
                effects.extend(self.shell.handle(action, &sctx));
            }
        }
        self.sync_key_mapper();
        for e in effects {
            self.apply(&ctx, e);
        }
        self.tick_wii(&ctx, focused);
        if self.shell.volume.is_none() {
            self.volume_until = None;
        } else if self.volume_until.is_some_and(|t| Instant::now() >= t) {
            self.shell.volume = None;
            self.volume_until = None;
        }
        // Over an app and nothing left to show: back to the app, or to
        // CatosTV when something there was opened.
        if self.shell.volume.is_some() || self.shell.overlay().is_some() {
            self.leaving = None;
        }
        if let Some((page, media)) = self.over_app
            && self.leaving.is_none()
            && self.shell.volume.is_none()
            && self.shell.overlay().is_none()
        {
            let same = self.shell.page == page
                && (self.shell.fin.is_some() || self.shell.files.is_some()) == media;
            let to_app = same && !std::mem::take(&mut self.leave_to_shell);
            self.leaving = Some((to_app, 2, Instant::now()));
            if !to_app {
                self.over_app = None;
            }
        }
        if self.mapper.needs_tick() {
            ctx.request_repaint();
        }

        // Settings → Network with Wi-Fi on: look for networks, and again
        // every 30 s while it shows.
        if self.shell.page == Page::Settings
            && self.shell.current_category() == catostv_core::settings::Category::Network
            && self.sys.wifi_on == Some(true)
            && self.shell.overlay().is_none()
            && self.shell.wifi_scan != catostv_core::installer::Scan::Busy
            && self
                .wifi_scanned
                .is_none_or(|t| t.elapsed() > Duration::from_secs(30))
        {
            self.wifi_scanned = Some(Instant::now());
            // A refresh keeps the list it has until the new one comes.
            if !matches!(self.shell.wifi_scan, catostv_core::installer::Scan::Done(_)) {
                self.shell.wifi_scan = catostv_core::installer::Scan::Busy;
            }
            self.apply(&ctx, Effect::ScanWifi);
        }
        // Settings → Updates opened: check once.
        if self.shell.page == Page::Settings
            && catostv_core::settings::Category::ALL.get(self.shell.settings_cat)
                == Some(&catostv_core::settings::Category::Updates)
            && self.sys.updates.check.is_none()
            && !self.sys.updates.checking
        {
            self.apply(&ctx, Effect::CheckUpdates);
        }
        if self.shell.page == Page::Store
            && self.shell.current_store_cat() == catostv_core::shell::StoreCat::Updates
            && self.sys.flatpak_available
            && self.sys.updates.apps_check.is_none()
            && !self.sys.updates.apps_checking
            && !self.sys.updates.apps_installing
        {
            self.apply(&ctx, Effect::CheckAppUpdates);
        }
        if self.shell.page == Page::Store
            && self.front().is_none()
            && matches!(
                self.shell.current_store_cat(),
                catostv_core::shell::StoreCat::CatosApps | catostv_core::shell::StoreCat::Updates
            )
        {
            self.check_catos_apps(false);
        }
        // While an update installs, follow its progress.
        if matches!(self.sys.updates.install, Some(InstallState::Running(..))) {
            use catostv_core::updates::{read_state, read_versions};
            self.follow_install(&ctx, read_state(), read_versions());
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        let views = self.look_around();
        self.tick_home_bg(&ctx);
        // (Not as usual yet.)
        let waits = self.waits_for_display(&ctx);
        let media = self.visible_media();
        let sctx = ShellContext {
            apps: &views,
            running: &self.running,
            sys: &self.sys,
            prefs: &self.prefs,
            display: &self.display,
            media: &media,
        };
        self.shell.clamp(&sctx);
        let due = |(_, at): &mut (u64, Instant)| at.elapsed() >= STILL_THERE;
        for (window, _) in self.asked.extract_if(.., due) {
            self.shell.still_open(window, &sctx);
        }
        let mut c = Canvas::new(ui, self.display.safe_area_pct);
        c.by = self.by;
        let now = Instant::now();
        if matches!(&self.toast, Some((_, until)) if now >= *until) {
            self.toast = None;
        }
        let toast = self.toast.as_ref().map(|(text, until)| {
            let left = until.saturating_duration_since(now).as_secs_f32();
            (text.as_str(), (left / 0.3).clamp(0.0, 1.0))
        });
        if self
            .launch_end
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() > Duration::from_millis(400))
        {
            self.launch_end = None;
        }
        if let Some(s) = self.saver.as_mut() {
            let px = ctx.content_rect().size() * ctx.pixels_per_point();
            s.tick(&ctx, [px.x.round() as u32, px.y.round() as u32]);
        }
        let saver_clock = view::clock(self.prefs.clock_24h);
        let confirm_left = self
            .confirm_deadline
            .map(|d| d.saturating_duration_since(now).as_secs() + 1);
        self.meter = self.prefs.performance.then(|| {
            let scene = Scene {
                running: self.running.clone(),
                home: views.clone(),
                sys: self.sys.clone(),
                display: self.display.primary.clone(),
            };
            match self.meter.take() {
                Some(meter) => {
                    meter.see(scene);
                    meter
                }
                None => Meter::start(scene),
            }
        });
        // CPU and memory: every 2 s while they are to be seen.
        if self.shell.shows_usage()
            && self
                .usage_at
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
        {
            let known = running::known(&self.running.cards, &views);
            let sampler = self.sampler.clone();
            self.jobs
                .spawn(move || Msg::Usage(lock(&sampler).sample(&known)));
            self.usage_at = Some(now);
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        // Drawn empty this frame (CatosTV is about to go behind an app, or
        // has just come back from a game).
        let frame_blank = waits || lock(&self.watch).blank.is_some();
        view::draw(
            &c,
            &ShellView {
                thumbs: &self.thumbs,
                shots: &self.store_shots,
                fin_cache: &self.fin_images,
                fin_wanted: &self.fin_wanted,
                page_t: {
                    if self.shell.page != self.last_page {
                        self.last_page = self.shell.page;
                        self.page_since = now;
                    }
                    (now.duration_since(self.page_since).as_secs_f32() / 0.28).min(1.0)
                },
                launching: self
                    .launching
                    .as_ref()
                    .map(|(id, t)| (id.as_str(), t.elapsed().as_secs_f32())),
                launch_splash: self
                    .launching
                    .as_ref()
                    .map(|(id, t)| (id.as_str(), t.elapsed().as_secs_f32(), 1.0))
                    .or_else(|| {
                        self.launch_end.as_ref().and_then(|(id, t)| {
                            let k = 1.0 - t.elapsed().as_secs_f32() / 0.4;
                            (k > 0.0).then_some((id.as_str(), 10.0, k))
                        })
                    }),
                launch_says: self.launching.as_ref().map_or(vec![], |(_, t)| {
                    let step = self.steam_step.as_ref().and_then(|(step, _)| *step);
                    view::opening_says(self.launch_start, step, t.elapsed())
                }),
                since_start: self.started.elapsed().as_secs_f32(),
                shell: &self.shell,
                ctx: &sctx,
                images: &self.images,
                store_icons: &self.store_icons,
                toast,
                confirm_left,
                now: keys::now(&ctx),
                over_app: self.over_app.is_some(),
                blank: frame_blank,
                volume_t: self.volume_since.elapsed().as_secs_f32() / 0.22,
                home_bg: self.home_bg.as_ref().map(|(_, s)| s),
                saver: self
                    .saver
                    .as_ref()
                    .map(|show| catostv::ui::saver::SaverView {
                        show,
                        weather: self.weather.as_ref().map(|(w, _)| w),
                        time: &saver_clock.time,
                        date: &saver_clock.date,
                        night: !(6..19).contains(&saver_clock.hour),
                        now: keys::now(&ctx),
                        blank: self.blank_since.is_some(),
                    }),
            },
        );
        if self.saver.is_some() && self.blank_since.is_none() {
            // The slow zoom and the cross-fades.
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        // The Home backdrop drifts slowly: keep frames coming while
        // Home is on screen; ~30 fps is plenty for slow light.
        if self.prefs.theme != prefs::Theme::Flat
            && self.prefs.home_background == "glow"
            && self.shell.page == catostv_core::shell::Page::Home
            && self.blank_since.is_none()
            && self.last_input.elapsed() < Duration::from_secs(3)
        {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        let fin_loading = self.shell.fin.as_ref().is_some_and(|f| {
            matches!(f.home, catostv_core::installer::Scan::Busy)
                || matches!(
                    f.screen(),
                    Some(
                        fin::Screen::Connect {
                            servers: catostv_core::installer::Scan::Busy,
                            ..
                        } | fin::Screen::SignIn { busy: true, .. }
                            | fin::Screen::PlexLink { .. }
                            | fin::Screen::PlexServers { busy: true, .. }
                            | fin::Screen::Library {
                                items: catostv_core::installer::Scan::Busy,
                                ..
                            }
                    )
                )
        });
        let busy = toast.is_some()
            || self.shell.volume.is_some()
            || self.leaving.is_some()
            || fin_loading
            || self.launching.is_some()
            || self.launch_end.is_some()
            || self.started.elapsed().as_secs_f32() < view::INTRO_SECS
            || confirm_left.is_some()
            || self.animating()
            || now.duration_since(self.page_since).as_secs_f32() < 0.3;
        self.hits = c.take_hits();
        self.unit = c.len(1.0);
        if self.launching.is_some() {
            // Its picture covers them.
            self.hits.clear();
        }
        if self.hand.is_here() && self.saver.is_none() && !frame_blank {
            let on = self.under_hand().is_some_and(|t| self.is_button(t));
            if self.hand.comes_onto(on) {
                let _ = hands::tell(&hands::News::On(on));
            }
        }
        self.fetch_fin_images();
        {
            let mut w = lock(&self.watch);
            let now = Instant::now();
            w.last_frame = Some(now);
            if frame_blank {
                w.blank_drawn = Some(now);
            }
            w.is_over(self.over_app.is_some());
            w.primary_output.clone_from(&self.display.primary);
        }
        // A couple of frames after leaving began (blank, or CatosTV drawn
        // in full again), the window moves.
        if let Some((to_app, n, since)) = self.leaving {
            if to_app && since.elapsed().as_secs_f32() < catostv::motion::SHEET {
                ctx.request_repaint();
            } else if n > 0 {
                if to_app && n == 2 {
                    lock(&self.watch).blank = Some(Instant::now());
                }
                self.leaving = Some((to_app, n - 1, since));
                ctx.request_repaint();
            } else {
                self.leaving = None;
                self.over_app = None;
                let front = self.front().filter(|f| to_app && self.can_show(f));
                match front {
                    Some(id) => {
                        let _ = compositor::shell_off_app(&mut SystemRunner, self.appliance);
                        lock(&self.watch).over = None;
                        self.show_app(&ctx, &id);
                    }
                    None => {
                        lock(&self.watch).blank = None;
                        let _ = compositor::show_shell_workspace(&mut SystemRunner, self.appliance);
                    }
                }
            }
        }
        if busy {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }
}

fn main() -> eframe::Result {
    catostv::run_app(desk::SHELL, "CatosTV", ShellApp::new)
}

/// How long a just-launched Android app gets to show its window before
/// the shell switches to the app desktop anyway.
const ANDROID_WINDOW_WAIT: Duration = Duration::from_secs(15);

/// The display this window is on, if there is one, and the window.
fn sizes(ctx: &egui::Context) -> (Option<egui::Vec2>, egui::Vec2) {
    let (display, window) = ctx.input(|i| (i.viewport().monitor_size, i.viewport_rect().size()));
    (display.filter(|m| m.x > 0.0 && m.y > 0.0), window)
}

fn running_game() -> Option<lend::Game> {
    lend::game(&env::runtime_dir(), Path::new("/proc"))
}

/// The first game that has the Wii Remotes, and only holding Home leads out
/// of it: say so. Returns whether that was said.
fn tell_way_out(game: &lend::Game) -> bool {
    if !game.wii || wii_status::Status::read().is_none_or(|s| s.remotes.is_empty()) {
        return false;
    }
    let (title, text) = (
        catostv::i18n::tr("The Wii Remote belongs to the game now"),
        catostv::i18n::tr("Hold Home for Quick settings, and to end the game."),
    );
    let note = Cmd::new("notify-send").args(["-a", "CatosTV", "-t", "7000", &title, &text]);
    std::thread::spawn(move || SystemRunner.run(&note));
    true
}

fn smaller_than_display(ctx: &egui::Context) -> bool {
    let (display, window) = sizes(ctx);
    display.is_some_and(|m| window.x < m.x * 0.98 || window.y < m.y * 0.98)
}

/// Block until a compositor window matches `want` (see `toplevel::matches`)
/// or `budget` is used up. Returns whether it appeared.
/// The shell's window fills its screen: when the TV's output went
/// away and came back (TV off/on, wake, a mode or scale change), labwc
/// dropped the window's full-screen geometry and Home showed in a
/// 1920×1080 corner of the 4K screen until the interface was restarted.
/// Not full screen, or smaller than the screen → ask again (every 2 s at
/// most, toggling off first when labwc still calls it full screen).
/// On a cold boot the TV can show up well after the shell started, with no
/// screen to be full on until then: a screen that appears or changes size
/// starts the quick tries again at once. True when the quick tries did
/// not help.
fn refit_full_screen(
    ctx: &egui::Context,
    last: &mut Option<Instant>,
    tries: &mut u32,
    seen: &mut Option<egui::Vec2>,
) -> bool {
    let (monitor, screen) = sizes(ctx);
    let full = ctx.input(|i| i.viewport().fullscreen);
    if monitor != *seen {
        *seen = monitor;
        *tries = 0;
        *last = None;
    }
    // No screen (TV off or not detected yet): nothing to fill.
    let Some(m) = monitor else {
        return false;
    };
    let smaller = smaller_than_display(ctx);
    let not_full = full == Some(false);
    if !(smaller || not_full) {
        *tries = 0;
        return false;
    }
    // Three quick tries, then once a minute: a size check that never
    // agrees (an unusual output) must not toggle full screen forever.
    let wait = if *tries <= 3 { 2 } else { 60 };
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(wait)) {
        return false;
    }
    if *tries == 3 {
        *tries += 1;
        *last = Some(Instant::now());
        return true;
    }
    *last = Some(Instant::now());
    *tries += 1;
    eprintln!(
        "catostv: window {:.0}×{:.0} on a {:.0}×{:.0} screen (full screen: {:?}); filling it again",
        screen.x, screen.y, m.x, m.y, full
    );
    if full == Some(true) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
    false
}

/// How long to wait for Android to report the opened app in front (a
/// cold start of a big app such as YouTube takes several seconds).
const ANDROID_TOP_WAIT: Duration = Duration::from_secs(12);
/// Settle focus for Android windows revealed without a confirmed launch.
const ANDROID_FIRST_FRAME: Duration = Duration::from_millis(500);

/// Wait until `android-watch` reports `pkg` as Android's front app.
fn wait_for_android_top(pkg: &str, budget: Duration, stable: Duration) -> bool {
    let started = Instant::now();
    let mut ready = android::LaunchReady::default();
    loop {
        if ready.observe(
            pkg,
            android::top_for_launch(pkg).as_deref(),
            started.elapsed(),
            stable,
        ) {
            return true;
        }
        if started.elapsed() >= budget {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Is the window pattern Android's (Waydroid's full-screen window, or any
/// Waydroid window)? Case-insensitive, as window matching is.
/// Before CatosTV goes behind an app: draw an empty frame and wait until it
/// is on screen (up to 0.4 s). What the window shows when it goes is what
/// shows again, for a moment, when it comes back; empty, coming back is a
/// fade from dark into Home rather than an old page flashing up.
fn wait_for_blank(watch: &Arc<Mutex<Watch>>, ui: &egui::Context) {
    let since = Instant::now();
    lock(watch).goes_blank(since);
    ui.request_repaint();
    while since.elapsed() < Duration::from_millis(400) {
        if lock(watch).blank_drawn.is_some_and(|t| t > since) {
            // One more frame's time for it to reach the screen.
            std::thread::sleep(Duration::from_millis(20));
            return;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn known(apps: &[desk::App], id: &str) -> desk::App {
    let app = apps.iter().find(|a| a.id == id);
    app.cloned().unwrap_or_else(|| desk::App {
        id: id.into(),
        ..desk::App::default()
    })
}

fn is_android_window(pattern: &str) -> bool {
    pattern.to_ascii_lowercase().starts_with("waydroid")
}

fn wait_for_window(want: &str, budget: Duration) -> bool {
    let started = Instant::now();
    loop {
        if let Ok(list) = catostv_core::toplevel::list()
            && list
                .iter()
                .any(|t| catostv_core::toplevel::matches(&t.app_id, want))
        {
            return true;
        }
        if started.elapsed() >= budget {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_in_front_of_a_dark_home_screen() {
        let mut w = Watch {
            last_frame: Some(Instant::now()),
            ..Watch::default()
        };
        assert!(!w.is_behind());
        w.last_frame = Instant::now().checked_sub(2 * HIDDEN_AFTER);
        assert!(w.is_behind());
        w.dark = Dark::Yes;
        assert!(!w.is_behind());
        // Nor while the display comes on, nor before the next frame.
        w.stirs();
        assert!(w.dark == Dark::Ending && !w.is_behind());
        assert!(w.is_back() && !w.is_behind());
        // Behind an app everything is pressed in the app.
        w.last_frame = Instant::now().checked_sub(2 * HIDDEN_AFTER);
        w.stirs();
        assert!(w.is_behind() && !w.is_back() && w.is_behind());
    }

    /// Quick settings go blank over an app, and once more before the app comes.
    #[test]
    fn what_is_in_front_does_not_flicker() {
        let now = Instant::now();
        let mut w = Watch {
            last_frame: Some(now),
            ..Watch::default()
        };
        w.goes_blank(now);
        assert!(!w.is_hidden(), "the app comes in a moment");
        w.blank = now.checked_sub(2 * BEHIND_APP_AFTER);
        assert!(w.is_hidden());
        w.goes_blank(now);
        assert!(w.is_hidden());
    }

    #[test]
    fn the_keyboard_waits_for_the_app() {
        use uinput::Front;
        let app = Some("firefox".to_string());
        let mut w = Watch {
            foreground: app.clone(),
            keyboard: app.clone(),
            ..Watch::default()
        };
        assert!(!w.opens_keyboard(Front::Shell, true));
        assert!(!w.opens_keyboard(Front::App, true), "not in front yet");
        assert!(w.opens_keyboard(Front::App, false));
        assert!(!w.opens_keyboard(Front::App, false), "only once");
        // The app ends before it is there: that was it, for the next one and
        // for itself.
        w.keyboard = app.clone();
        w.foreground = None;
        assert!(!w.opens_keyboard(Front::Shell, true));
        w.foreground = app;
        assert!(!w.opens_keyboard(Front::App, false));
    }

    /// The shell as it runs, without a screen: frame after frame, with what is
    /// pressed in each.
    struct Tv {
        app: ShellApp,
        ctx: egui::Context,
    }

    impl Tv {
        fn new() -> Self {
            a_home_of_its_own();
            let ctx = egui::Context::default();
            let mut app = ShellApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
            // This computer isn't the TV: it is not asked for anything.
            app.refreshing = true;
            app.playback_reading = true;
            app.power = display::PowerSwitch::with_worker(|_| {});
            let mut tv = Self { app, ctx };
            tv.runs_for(0.1);
            tv
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            let size = egui::vec2(1280.0, 720.0);
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            let mut out = self.ctx.clone().run_ui(input, |ui| {
                use eframe::App;
                let mut frame = eframe::Frame::_new_kittest();
                self.app.logic(&ui.ctx().clone(), &mut frame);
                self.app.ui(ui, &mut frame);
            });
            out.textures_delta.clear();
        }

        fn runs_for(&mut self, secs: f64) {
            let t0 = Instant::now();
            while t0.elapsed().as_secs_f64() < secs {
                self.frame(vec![]);
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        /// Nobody has pressed anything for a minute.
        fn goes_black(&mut self) {
            self.app.last_input = ago(61);
            self.frame(vec![]);
            assert!(self.app.blank_since.is_some());
        }

        /// Two seconds later its display is off, and nothing is drawn.
        fn goes_off(&mut self) {
            self.goes_black();
            self.app.blank_since = Some(ago(2));
            self.frame(vec![]);
            assert!(self.app.power.is_off());
            lock(&self.app.watch).last_frame = Some(ago(60));
        }

        fn opened_or_moved(&self) -> bool {
            self.app.shell.files.is_some() || self.app.shell.moving
        }
    }

    fn ago(secs: u64) -> Instant {
        let long = Duration::from_secs(secs);
        Instant::now().checked_sub(long).expect("up for a minute")
    }

    /// Not that of whoever runs these tests. It is thrown away with the
    /// programs that are built for them.
    fn a_home_of_its_own() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let built = std::env::current_exe().unwrap();
            let home = built.with_file_name("catostv-shell-test");
            let _ = std::fs::remove_dir_all(&home);
            let config = home.join(".config/catostv");
            std::fs::create_dir_all(&config).unwrap();
            std::fs::create_dir_all(home.join("run")).unwrap();
            let apps = "[[app]]\nname = \"Files\"\ncommand = \"catostv:files\"\n\
                        [[app]]\nname = \"Catfyn\"\ncommand = \"catostv:fin\"\n";
            std::fs::write(config.join("apps.toml"), apps).unwrap();
            // The other theme fetches a picture.
            let prefs = "theme = flat\nscreensaver = false\nscreensaver_minutes = 1\n";
            std::fs::write(config.join("ui.conf"), prefs).unwrap();
            // SAFETY: nothing else reads the environment meanwhile: every
            // shell here is made after this.
            unsafe {
                std::env::set_var("HOME", &home);
                std::env::set_var("XDG_RUNTIME_DIR", home.join("run"));
                std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
                std::env::set_var("XDG_STATE_HOME", home.join("state"));
                std::env::set_var("XDG_CACHE_HOME", home.join("cache"));
                std::env::set_var("XDG_DATA_HOME", home.join("data"));
                std::env::remove_var("CATOSTV_APPLIANCE");
                std::env::remove_var("WAYLAND_DISPLAY");
            }
        });
    }

    /// OK, and a click on the first app.
    fn presses(tv: &Tv) -> [[egui::Event; 2]; 2] {
        let on_files = |(_, t): &&(Rect, Target)| matches!(t, Target::Rail(0));
        let files = tv.app.hits.iter().find(on_files).unwrap().0.center();
        let key = |pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: files,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        [[true, false].map(key), [true, false].map(button)]
    }

    #[test]
    fn what_lights_a_dark_tv_does_nothing_else() {
        let lights = |off: bool, held: f64, which: usize| {
            let mut tv = Tv::new();
            let [down, up] = presses(&tv)[which].clone();
            let what = format!("{down:?}, off: {off}, held: {held}");
            if off {
                tv.goes_off()
            } else {
                tv.goes_black()
            }
            tv.frame(vec![down.clone()]);
            tv.runs_for(held);
            tv.frame(vec![up.clone()]);
            tv.runs_for(0.05);
            assert!(tv.app.blank_since.is_none(), "lights it: {what}");
            assert!(!tv.opened_or_moved(), "{what}");
            let again = |tv: &mut Tv| {
                tv.frame(vec![down.clone()]);
                tv.frame(vec![up.clone()]);
                tv.frame(vec![]);
            };
            if held < 1.0 {
                again(&mut tv);
                assert!(!tv.opened_or_moved(), "nobody sees it yet: {what}");
                tv.runs_for(1.1 - held);
            }
            again(&mut tv);
            assert!(tv.app.shell.files.is_some(), "then it works: {what}");
        };
        std::thread::scope(|s| {
            for off in [false, true] {
                // Tapped, or held until the picture is there.
                for held in [0.05, 1.2] {
                    for which in 0..2 {
                        s.spawn(move || lights(off, held, which));
                    }
                }
            }
        });
    }

    #[test]
    fn a_dark_tv_that_something_else_has_lit_shows_home() {
        // The TV was plugged in again a moment after it went off.
        let mut tv = Tv::new();
        tv.goes_off();
        lock(&tv.app.watch).last_frame = Some(Instant::now());
        tv.runs_for(1.7);
        assert!(tv.app.blank_since.is_none() && !tv.app.power.is_off());
        // Shift, which only the compositor tells of. The picture is black, and
        // then the display is off.
        for off in [false, true] {
            let mut tv = Tv::new();
            if off {
                tv.goes_off()
            } else {
                tv.goes_black()
            }
            lock(&tv.app.watch).last_frame = Some(Instant::now());
            tv.frame(vec![]);
            assert!(tv.app.blank_since.is_some(), "nobody there, off: {off}");
            lock(&tv.app.watch).stirs();
            tv.app.power.waker()();
            tv.frame(vec![]);
            assert!(tv.app.blank_since.is_none(), "off: {off}");
        }
    }
}
