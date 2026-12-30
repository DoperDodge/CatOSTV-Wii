//! Settings → Bluetooth → Wii Remote.
//!
//! The pages are lists of rows like every other settings page. They open on
//! top of the category they were opened from, and Back leads out again. The
//! dialogs connect, test and calibrate a remote and change its buttons.
//!
//! What a remote does right now comes from catostv-inputd's status file
//! (`SystemSnapshot::wii`). The GUI keeps it fresh for as long as
//! [`Shell::wii_watch`] asks for it, and passes on what the remote does while
//! a dialog is listening ([`Shell::on_wii_button`], [`Shell::on_wii_status`]).
//! Nothing here changes the settings itself: a change is a whole new
//! [`Config`] in [`WiiEffect::Save`].

use super::*;
use crate::settings::{Row, SystemSnapshot, on_off, row};
use crate::wiimote::action::{Action as WiiAction, Group};
use crate::wiimote::bindings::Trigger;
use crate::wiimote::button::{Button, ButtonSet, Part};
use crate::wiimote::config::{Bar, Config, MAX_NAME, OFF_AFTER, PointerSettings, clean_name};
use crate::wiimote::device::{Extension, Kind};
use crate::wiimote::pairing::{PairError, PairEvent};
use crate::wiimote::pointer::{Aim, calibrate};
use crate::wiimote::profile::{Builtin, Conflict, Hand, Profile, StickUse, builtins};
use crate::wiimote::seat::Id;
use crate::wiimote::status::{Infrared, Remote, Status};

/// Wii Remotes: their settings, and what catostv-inputd last said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WiiInfo {
    /// `None`: the service isn't running.
    pub status: Option<Status>,
    pub config: Config,
}

/// How long the driver may take to make input devices of a new connection.
const DRIVER_SECS: f64 = 8.0;
/// Holding B this long leaves the test page.
pub const LEAVE_TEST_SECS: f64 = 1.0;
/// Aims kept while a calibration target is pointed at (a third of a second).
const AIM_SAMPLES: usize = 10;
/// One step of the pointer's amounts.
const AMOUNT_STEP: i32 = 5;

// ------------------------------------------------------------------ texts

/// Puts an English text into the interface language.
pub type Tr<'a> = &'a dyn Fn(&str) -> String;

/// For the search and the tests: the English text itself.
pub fn english(text: &str) -> String {
    text.to_string()
}

/// `A`, `1 + 2`, `Hold Home`.
pub fn trigger_text(t: Trigger, tr: Tr) -> String {
    held(t, buttons_text(t, tr), tr)
}

fn buttons_text(t: Trigger, tr: Tr) -> String {
    let names: Vec<String> = t.buttons.iter().map(|b| tr(b.label())).collect();
    names.join(" + ")
}

fn held(t: Trigger, names: String, tr: Tr) -> String {
    if t.hold {
        tr("Hold %1").replace("%1", &names)
    } else {
        names
    }
}

/// Several controls in one line: `2, Classic Y`. The Classic Controller has
/// some buttons of the same name.
pub fn triggers_text(all: &[Trigger], tr: Tr) -> String {
    let one = |t: &Trigger| {
        let names = buttons_text(*t, tr);
        let names = match t.buttons.part() {
            Some(Part::Classic) => tr("Classic %1").replace("%1", &names),
            _ => names,
        };
        held(*t, names, tr)
    };
    all.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// What a control does, an app by its name (a hidden one stays unnamed).
pub fn action_text(a: &WiiAction, ctx: &ShellContext, tr: Tr) -> String {
    if let WiiAction::Launch(id) = a {
        return key_app_name(id, ctx)
            .map_or_else(|| tr("Open app"), |name| tr("Open %1").replace("%1", name));
    }
    let (text, detail) = a.label();
    match detail {
        Some(d) => tr(text).replace("%1", &tr(&d)),
        None => tr(text),
    }
}

/// The shipped profiles are named in the interface language, the user's own
/// the way they were typed.
pub fn profile_text(p: &Profile, tr: Tr) -> String {
    if p.builtin().is_some() {
        tr(&p.name)
    } else {
        p.name.clone()
    }
}

/// A profile's controls in the order of the remote: its own buttons before
/// the Classic Controller's, single ones before chords, short before long.
pub fn controls(p: &Profile) -> Vec<Trigger> {
    let mut v: Vec<Trigger> = p.bindings.iter().map(|b| b.trigger).collect();
    v.sort_by_key(|t| {
        let first = t.buttons.iter().next();
        (first, t.buttons.len(), t.buttons, t.hold)
    });
    v
}

/// "Battery 3 of 4", or that the remote did not say. Nothing at first.
pub fn battery_text(r: &Remote, tr: Tr) -> String {
    match r.battery {
        Some(0) => tr("Battery empty"),
        Some(n) => tr("Battery %1 of 4").replace("%1", &n.to_string()),
        None if r.battery_awaited => String::new(),
        None => tr("Battery not reported"),
    }
}

/// What the row and the sheet of a connected remote say about it.
fn details(r: &Remote, tr: Tr) -> String {
    let mut v = vec![
        tr("Player %1").replace("%1", &r.id.to_string()),
        battery_text(r, tr),
    ];
    v.retain(|t| !t.is_empty());
    if r.extension != Extension::None {
        v.push(tr(r.extension.label()));
    }
    v.join(" · ")
}

/// Shown wherever the light is missing.
pub const IR_MISSING: &str =
    "IR tracking not detected: center the powered sensor bar right above or below the TV";

/// Settings → … → Help: what goes wrong, and what helps.
pub const WII_HELP: [(&str, &str); 7] = [
    (
        "The remote isn't found",
        "Take off the battery cover, choose \"Connect a Wii Remote\", then press the red SYNC button once: the four lights blink for about 20 seconds. Holding 1 and 2 doesn't work here. Weak batteries, or a Wii or another computer that is on nearby, can get in the way.",
    ),
    (
        "It doesn't connect again",
        "Press any button on the remote and wait a few seconds. A remote that was connected to a Wii or another device in the meantime has forgotten this TV: connect it with SYNC once more.",
    ),
    (
        "No IR signal detected",
        "The remote sees two groups of infrared lights in the sensor bar. The bar needs power (from a Wii, a USB port or batteries) and belongs right above or below the middle of the TV. Stand 1 to 4 meters away. Sunlight, lamps and candles near the TV can confuse it. The buttons work without it.",
    ),
    (
        "The hand is off or shaky",
        "Calibrate the pointer, and check that \"Sensor bar\" on the Pointer page says where the bar really is. More smoothing and a stronger jitter filter calm the hand.",
    ),
    (
        "A button does nothing in an app",
        "Buttons press keyboard keys, click or act as a game controller. Whether that does something is up to the app. Choose another profile for it under Buttons → Profiles for single apps; \"Pointer and mouse\" works in most.",
    ),
    (
        "Which hardware works",
        "Nintendo's Wii Remote (RVL-CNT-01) and Wii Remote Plus (RVL-CNT-01-TR), with a Nunchuk, Classic Controller or MotionPlus. Many copies work partly or not at all. The Bluetooth adapter has to support Bluetooth Classic, not only Low Energy.",
    ),
    (
        "Driver or service missing",
        "The kernel's hid-wiimote driver turns the remote into an input device. When this TV says it is missing, update CatosTV and restart. The Wii Remote service passes on what the remote does. It starts by itself within seconds; if it stays \"Not running\", restart the TV.",
    ),
];
const HELP_FIND: usize = 0;
const HELP_AGAIN: usize = 1;
const HELP_INFRARED: usize = 2;
const HELP_HARDWARE: usize = 5;
const HELP_DRIVER: usize = 6;

/// Where Help opens after a failed attempt to connect.
fn help_for(e: PairError) -> usize {
    match e {
        PairError::NotFound | PairError::Refused | PairError::Off => HELP_FIND,
        PairError::NoConnection => HELP_AGAIN,
        PairError::Service | PairError::NoAdapter => HELP_HARDWARE,
        PairError::NoDriver => HELP_DRIVER,
    }
}

// ---------------------------------------------------------------- remotes

/// A Wii Remote this TV knows.
#[derive(Debug, Clone, PartialEq)]
pub struct WiiRemote {
    pub address: String,
    pub kind: Kind,
    pub connected: bool,
    /// BlueZ no longer has its pairing.
    pub unpaired: bool,
    /// Its number, once its driver is up.
    pub id: Option<Id>,
}

impl WiiRemote {
    pub fn status<'a>(&self, sys: &'a SystemSnapshot) -> Option<&'a Remote> {
        sys.wii.status.as_ref()?.by_address(&self.address)
    }
}

/// The paired Wii Remotes, then any that only their driver knows yet.
pub fn wii_remotes(sys: &SystemSnapshot) -> Vec<WiiRemote> {
    let status = sys.wii.status.as_ref();
    let mut v: Vec<WiiRemote> = sys
        .bt_devices
        .iter()
        .filter_map(|d| {
            let id = status.and_then(|s| s.by_address(&d.address)).map(|r| r.id);
            Some(WiiRemote {
                address: d.address.clone(),
                kind: Kind::of(&d.name).filter(|k| k.is_remote())?,
                connected: id.is_some() || bt_connected(sys, &d.address),
                unpaired: bt_unpaired(sys, &d.address),
                id,
            })
        })
        .collect();
    for r in status.map_or(&[][..], |s| &s.remotes) {
        if !v.iter().any(|w| w.address.eq_ignore_ascii_case(&r.address)) {
            v.push(WiiRemote {
                address: r.address.clone(),
                kind: r.kind,
                connected: true,
                unpaired: false,
                id: Some(r.id),
            });
        }
    }
    v
}

/// "Connected", "2 connected", "Not connected", or nothing at all.
pub fn summary(sys: &SystemSnapshot, tr: Tr) -> String {
    let remotes = wii_remotes(sys);
    match remotes.iter().filter(|r| r.connected).count() {
        0 if remotes.is_empty() => String::new(),
        0 => tr("Not connected"),
        1 => tr("Connected"),
        n => tr("%1 connected").replace("%1", &n.to_string()),
    }
}

/// The row that opens these pages.
pub(crate) fn entry_row(sys: &SystemSnapshot) -> Row {
    row(
        RowId::Wii(WiiRow::Open),
        "Wii Remote",
        "",
        summary(sys, &english),
        RowKind::Action,
    )
}

/// The remote the pages without one of their own are about.
fn main_remote(sys: &SystemSnapshot) -> Option<&Remote> {
    sys.wii.status.as_ref()?.main()
}

/// The profile the remote has here: the default, or the one that "next
/// profile" led to.
fn in_use(sys: &SystemSnapshot) -> &Profile {
    let config = &sys.wii.config;
    main_remote(sys)
        .filter(|r| r.switched)
        .and_then(|r| config.get(&r.profile))
        .unwrap_or_else(|| config.active())
}

/// "Next profile" was pressed on a remote, here or in an app, and it has not
/// come back to the one the settings say.
fn switched(sys: &SystemSnapshot) -> bool {
    (sys.wii.status.iter().flat_map(|s| &s.remotes)).any(|r| r.switched_anywhere)
}

/// What pressing these buttons means in a profile: the D-pad of a remote
/// that is held sideways for it is turned.
pub fn meant(buttons: ButtonSet, profile: &str, sys: &SystemSnapshot) -> ButtonSet {
    if turned(profile, sys) {
        buttons.map(Button::sideways)
    } else {
        buttons
    }
}

/// The other way round: where the remote has the buttons of a control.
pub fn pressed(control: ButtonSet, profile: &str, sys: &SystemSnapshot) -> ButtonSet {
    if turned(profile, sys) {
        control.map(Button::upright)
    } else {
        control
    }
}

fn turned(profile: &str, sys: &SystemSnapshot) -> bool {
    let extension = main_remote(sys).map_or(Extension::None, |r| r.extension);
    let profile = sys.wii.config.get(profile);
    profile.is_some_and(|p| p.turned(extension))
}

// ------------------------------------------------------------------ pages

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WiiPage {
    Main,
    Pointer,
    Buttons,
    /// The controls of one profile (its id).
    Profile(String),
    /// Which profile each app uses.
    Apps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WiiRow {
    /// Opens the pages (Settings → Bluetooth).
    Open,
    Pair,
    /// Something these pages need is missing.
    Problem,
    /// Index into [`wii_remotes`].
    Remote(usize),
    Infrared,
    Test,
    Pointer,
    Buttons,
    OffAfter,
    Help,
    // Pointer
    Enabled,
    Calibrate,
    Bar,
    Speed,
    Smoothing,
    Jitter,
    DeadZone,
    Acceleration,
    InvertX,
    InvertY,
    Display,
    Motion,
    Feedback,
    Look,
    ResetPointer,
    // Buttons and one profile
    Assign,
    /// Index into `Config::profiles`.
    Profile(usize),
    Apps,
    Use,
    /// Index into [`controls`].
    Control(usize),
    /// This profile leaves everything to the app.
    HandsOff,
    Hand,
    Stick,
    Sideways,
    Rename,
    Duplicate,
    Reset,
    Delete,
    /// Index into [`key_mapper_apps`].
    App(usize),
    Heading(u8),
}

impl WiiRow {
    /// Its slider goes from 0 to 100.
    pub(super) fn is_level(self) -> bool {
        level(&mut PointerSettings::default(), self).is_some()
    }

    pub fn icon(self) -> Option<&'static str> {
        Some(match self {
            Self::Open | Self::Remote(_) | Self::Profile(_) | Self::Use => "remote",
            Self::Pair => "plus",
            Self::Problem | Self::Help | Self::HandsOff => "info",
            Self::Infrared | Self::Bar => "sensor-bar",
            Self::Test => "check",
            Self::Pointer | Self::Enabled | Self::Look | Self::Hand | Self::Feedback => "pointer",
            Self::Buttons | Self::Assign | Self::Stick | Self::Sideways => "game",
            Self::OffAfter => "timer",
            Self::Calibrate => "target",
            Self::Speed | Self::Acceleration => "timer",
            Self::Smoothing | Self::Jitter | Self::DeadZone => "gear",
            Self::InvertX | Self::InvertY => "sync",
            Self::Display => "display",
            Self::Motion => "sync",
            Self::ResetPointer | Self::Reset => "refresh",
            Self::Apps => "grid",
            Self::Control(_) => "game",
            Self::Rename => "keyboard",
            Self::Duplicate => "plus",
            Self::Delete => "trash",
            Self::App(_) => return None,
            Self::Heading(_) => return None,
        })
    }
}

/// What the slider of a row sets.
fn level(p: &mut PointerSettings, id: WiiRow) -> Option<&mut u8> {
    Some(match id {
        WiiRow::Speed => &mut p.sensitivity,
        WiiRow::Smoothing => &mut p.smoothing,
        WiiRow::Jitter => &mut p.jitter,
        WiiRow::DeadZone => &mut p.dead_zone,
        WiiRow::Acceleration => &mut p.acceleration,
        _ => return None,
    })
}

/// A click on a slider.
pub(super) fn set_level(id: WiiRow, percent: u8, ctx: &ShellContext) -> Vec<Effect> {
    change(ctx, |c| {
        if let Some(n) = level(&mut c.pointer, id) {
            *n = percent;
        }
    })
}

/// The rows of a page, in the interface language.
pub(super) fn rows(page: &WiiPage, ctx: &ShellContext, tr: Tr) -> Vec<Row> {
    let config = &ctx.sys.wii.config;
    match page {
        WiiPage::Main => main_rows(ctx, tr),
        WiiPage::Pointer => pointer_rows(ctx, tr),
        WiiPage::Buttons => buttons_rows(ctx.sys, tr),
        WiiPage::Profile(id) => config
            .get(id)
            .map(|p| profile_rows(p, config, ctx, tr))
            .unwrap_or_default(),
        WiiPage::Apps => apps_rows(ctx, tr),
    }
}

fn heading(n: u8, title: String) -> Row {
    row(
        RowId::Wii(WiiRow::Heading(n)),
        &title,
        "",
        "",
        RowKind::Heading,
    )
}

fn main_rows(ctx: &ShellContext, tr: Tr) -> Vec<Row> {
    let sys = ctx.sys;
    let WiiInfo { status, config } = &sys.wii;
    let line = |id, title: &str, subtitle: &str, value: String, kind| {
        row(RowId::Wii(id), &tr(title), subtitle, value, kind)
    };
    let mut v = vec![line(
        WiiRow::Pair,
        "Connect a Wii Remote",
        "",
        String::new(),
        RowKind::Primary,
    )];
    // Only what is known to be missing.
    let problem = match status {
        None if sys.appliance => Some(("Wii Remote service", "Not running")),
        Some(s) if !s.driver => Some(("Driver for Wii Remotes", "Missing")),
        _ => None,
    };
    if let Some((title, value)) = problem {
        v.push(line(WiiRow::Problem, title, "", tr(value), RowKind::Action));
    }
    let remotes = wii_remotes(sys);
    for (i, r) in remotes.iter().enumerate() {
        let about = r.status(sys).map_or_else(String::new, |s| details(s, tr));
        let state = if r.connected {
            "Connected"
        } else if r.unpaired {
            "Pair again"
        } else {
            "Not connected"
        };
        v.push(line(
            WiiRow::Remote(i),
            r.kind.label(),
            &about,
            tr(state),
            RowKind::Action,
        ));
    }
    let main = main_remote(sys);
    if let Some(r) = main {
        let ir = r.infrared();
        let about = match ir {
            Infrared::NoSignal => tr(IR_MISSING),
            _ => String::new(),
        };
        v.push(line(
            WiiRow::Infrared,
            "Infrared",
            &about,
            tr(ir.label()),
            RowKind::Action,
        ));
    }
    v.push(
        line(
            WiiRow::Test,
            "Test the remote",
            "",
            String::new(),
            RowKind::Action,
        )
        .disabled_if(main.is_none()),
    );
    v.push(line(
        WiiRow::Pointer,
        "Pointer",
        "",
        tr(on_off(Some(config.pointer.enabled))),
        RowKind::Action,
    ));
    v.push(line(
        WiiRow::Buttons,
        "Buttons",
        "",
        profile_text(in_use(sys), tr),
        RowKind::Action,
    ));
    v.push(line(
        WiiRow::OffAfter,
        "Switch off when not used",
        "",
        match config.off_after {
            0 => tr("Never"),
            n => tr("After %1 min").replace("%1", &n.to_string()),
        },
        RowKind::Choice,
    ));
    v.push(line(
        WiiRow::Help,
        "Help",
        "",
        String::new(),
        RowKind::Action,
    ));
    v
}

fn pointer_rows(ctx: &ShellContext, tr: Tr) -> Vec<Row> {
    let p = &ctx.sys.wii.config.pointer;
    let status = ctx.sys.wii.status.as_ref();
    let line = |id, title: &str, subtitle: &str, value: String, kind| {
        row(RowId::Wii(id), &tr(title), &tr(subtitle), value, kind)
    };
    let toggle = |id, title: &str, subtitle: &str, on: bool| {
        let kind = RowKind::Toggle(Some(on));
        line(id, title, subtitle, tr(on_off(Some(on))), kind)
    };
    let slider = |id, title: &str, subtitle: &str, n: u8| {
        line(id, title, subtitle, n.to_string(), RowKind::Slider(n))
    };
    let choice = |id, title: &str, value: String| line(id, title, "", value, RowKind::Choice);
    let mut v = vec![toggle(
        WiiRow::Enabled,
        "Pointer",
        if status.is_some_and(|s| !s.pointer) {
            "Not available in this session"
        } else {
            ""
        },
        p.enabled,
    )];
    let rest = [
        line(
            WiiRow::Calibrate,
            "Calibrate",
            "",
            tr(if p.bounds.is_some() {
                "Calibrated"
            } else {
                "Not calibrated"
            }),
            RowKind::Action,
        )
        .disabled_if(main_remote(ctx.sys).is_none()),
        choice(WiiRow::Bar, "Sensor bar", tr(p.bar.label())),
        slider(WiiRow::Speed, "Speed", "", p.sensitivity),
        slider(WiiRow::Smoothing, "Smoothing", "", p.smoothing),
        slider(WiiRow::Jitter, "Jitter filter", "", p.jitter),
        slider(
            WiiRow::DeadZone,
            "Dead zone",
            "Sticks and tilting",
            p.dead_zone,
        ),
        slider(
            WiiRow::Acceleration,
            "Acceleration",
            "Sticks and turning",
            p.acceleration,
        ),
        toggle(WiiRow::InvertX, "Swap left and right", "", p.invert_x),
        toggle(WiiRow::InvertY, "Swap up and down", "", p.invert_y),
        choice(
            WiiRow::Display,
            "Screen",
            if p.display.is_empty() {
                tr("Automatic")
            } else {
                ctx.video_outputs()
                    .find(|o| o.name == p.display)
                    .map_or_else(|| p.display.clone(), |o| o.display_name())
            },
        ),
        toggle(
            WiiRow::Motion,
            "Point without a sensor bar",
            "By turning the remote; less exact",
            p.motion,
        ),
        toggle(WiiRow::Feedback, "Rumble on buttons", "", p.feedback),
        choice(WiiRow::Look, "Wii hand in apps", tr(p.look.label())),
    ];
    v.extend(rest.into_iter().map(|mut r| {
        r.disabled |= !p.enabled;
        r
    }));
    v.push(
        line(
            WiiRow::ResetPointer,
            "Reset the pointer",
            "",
            String::new(),
            RowKind::Action,
        )
        .disabled_if(*p == PointerSettings::default()),
    );
    v
}

fn buttons_rows(sys: &SystemSnapshot, tr: Tr) -> Vec<Row> {
    let config = &sys.wii.config;
    let now = in_use(sys);
    let mut v = vec![
        row(
            RowId::Wii(WiiRow::Assign),
            &tr("Set up a button"),
            "",
            "",
            RowKind::Primary,
        )
        .disabled_if(now.base == Builtin::HandsOff),
        heading(0, tr("Profiles")),
    ];
    let default = &config.active().id;
    v.extend(config.profiles.iter().enumerate().map(|(i, p)| {
        let about = match p.builtin() {
            Some(b) => tr(b.blurb()),
            None => tr("Your own"),
        };
        let value = if p.id == now.id {
            tr("In use")
        } else if p.id == *default {
            tr("Default")
        } else {
            String::new()
        };
        row(
            RowId::Wii(WiiRow::Profile(i)),
            &profile_text(p, tr),
            &about,
            value,
            RowKind::Action,
        )
    }));
    v.push(row(
        RowId::Wii(WiiRow::Apps),
        &tr("Profiles for single apps"),
        "",
        match config.apps.len() {
            0 => String::new(),
            n => n.to_string(),
        },
        RowKind::Action,
    ));
    v
}

fn profile_rows(p: &Profile, config: &Config, ctx: &ShellContext, tr: Tr) -> Vec<Row> {
    let line =
        |id, title: &str, value: String, kind| row(RowId::Wii(id), &tr(title), "", value, kind);
    let action = |id, title: &str| line(id, title, String::new(), RowKind::Action);
    let default = config.active().id == p.id;
    let mut v = vec![if default && !switched(ctx.sys) {
        line(WiiRow::Use, "Used everywhere", tr("In use"), RowKind::Info)
    } else {
        row(
            RowId::Wii(WiiRow::Use),
            &tr("Use this profile"),
            &match default {
                true => tr("The remote switched to another one"),
                false => String::new(),
            },
            "",
            RowKind::Primary,
        )
    }];
    let own = p.builtin().is_none();
    let hands_off = p.base == Builtin::HandsOff;
    if hands_off {
        v.push(row(
            RowId::Wii(WiiRow::HandsOff),
            &tr("Buttons and hand"),
            &tr("Holding Home still opens Home"),
            tr("Left to the app"),
            RowKind::Info,
        ));
    } else {
        v.push(action(WiiRow::Assign, "Set up a button"));
        v.extend(control_rows(p, ctx, tr));
    }
    if hands_off && !own && !p.is_changed() {
        return v;
    }
    v.push(heading(4, tr("Profile")));
    if own {
        v.push(action(WiiRow::Rename, "Rename"));
    }
    if !hands_off {
        v.push(action(WiiRow::Duplicate, "Duplicate"));
    }
    v.push(action(WiiRow::Reset, "Reset").disabled_if(!p.is_changed()));
    if own {
        v.push(action(WiiRow::Delete, "Delete"));
    }
    v
}

/// What the controls of a profile do, and how it uses the hand and the
/// stick.
fn control_rows(p: &Profile, ctx: &ShellContext, tr: Tr) -> Vec<Row> {
    let line =
        |id, title: &str, value: String, kind| row(RowId::Wii(id), &tr(title), "", value, kind);
    let mut v = Vec::new();
    let list = controls(p);
    for (n, part, title) in [
        (1, Part::Remote, "Buttons"),
        (2, Part::Classic, "Classic Controller"),
    ] {
        let mut titled = false;
        for (i, t) in list.iter().enumerate() {
            if t.buttons.part() != Some(part) {
                continue;
            }
            if !std::mem::replace(&mut titled, true) {
                v.push(heading(n, tr(title)));
            }
            let does = p
                .action_of(*t)
                .map_or_else(String::new, |a| action_text(a, ctx, tr));
            v.push(row(
                RowId::Wii(WiiRow::Control(i)),
                &trigger_text(*t, tr),
                "",
                does,
                RowKind::Action,
            ));
        }
    }
    v.push(heading(3, tr("Hand and stick")));
    v.push(line(
        WiiRow::Hand,
        "Hand pointer",
        tr(p.hand.label()),
        RowKind::Choice,
    ));
    v.push(line(
        WiiRow::Stick,
        "Stick",
        tr(p.stick.label()),
        RowKind::Choice,
    ));
    v.push(line(
        WiiRow::Sideways,
        "Held sideways",
        tr(on_off(Some(p.sideways))),
        RowKind::Toggle(Some(p.sideways)),
    ));
    v
}

fn apps_rows(ctx: &ShellContext, tr: Tr) -> Vec<Row> {
    let config = &ctx.sys.wii.config;
    let apps = key_mapper_apps(ctx);
    if apps.is_empty() {
        return vec![row(
            RowId::Wii(WiiRow::Problem),
            &tr("No apps"),
            "",
            "",
            RowKind::Info,
        )];
    }
    apps.iter()
        .enumerate()
        .map(|(i, a)| {
            let own = config.apps.get(&a.entry.id).and_then(|id| config.get(id));
            row(
                RowId::Wii(WiiRow::App(i)),
                &a.entry.name,
                "",
                own.map_or_else(|| tr("Default"), |p| profile_text(p, tr)),
                RowKind::Choice,
            )
        })
        .collect()
}

// ---------------------------------------------------------------- dialogs

#[derive(Debug, Clone, PartialEq)]
pub enum WiiPairStep {
    /// "Press SYNC": the search is on.
    Searching,
    /// A known one sleeps: any button on it connects it again.
    Waking {
        address: String,
    },
    /// A remote answered.
    Connecting,
    /// Connected; its driver is starting (since when).
    Starting {
        address: String,
        since: Option<f64>,
    },
    Done {
        address: String,
    },
    Failed(PairError),
}

/// A question before something is lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WiiAsk {
    /// A remote's address.
    Forget(String),
    DeleteProfile(String),
    ResetProfile(String),
    ResetPointer,
}

/// What a guided change is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WiiChange {
    pub profile: String,
    /// The control is known, what it does is being asked.
    pub control: Option<Trigger>,
    /// What this control does goes to another one.
    pub moved_from: Option<Trigger>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationStep {
    /// Where is the sensor bar?
    Bar,
    /// Point at this target (0 to 3, clockwise) and press A.
    Aim(usize),
    /// In use already: keep it?
    Check,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WiiCalibration {
    pub step: CalibrationStep,
    pub bar: Bar,
    /// What went wrong with the last press.
    pub note: Option<&'static str>,
    pub index: usize,
    /// Where the remote aimed at the targets that are done.
    aims: Vec<Aim>,
    recent: Vec<Aim>,
    before: PointerSettings,
}

impl WiiCalibration {
    fn new(now: &PointerSettings) -> Self {
        Self {
            step: CalibrationStep::Bar,
            bar: now.bar,
            note: None,
            index: usize::from(now.bar == Bar::Below),
            aims: Vec::new(),
            recent: Vec::new(),
            before: now.clone(),
        }
    }

    fn aim_at(&mut self, target: usize, note: Option<&'static str>) {
        self.step = CalibrationStep::Aim(target);
        self.note = note;
        self.index = 0;
        self.aims.truncate(target);
        self.recent.clear();
    }

    /// Where the remote points, without the twitch of the thumb that presses
    /// A: the middle one of the last few aims.
    fn steady(&self) -> Option<Aim> {
        let middle = |of: fn(&Aim) -> f64| {
            let mut v: Vec<f64> = self.recent.iter().map(of).collect();
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied()
        };
        Some(Aim {
            x: middle(|a| a.x)?,
            y: middle(|a| a.y)?,
        })
    }
}

#[derive(Debug, Clone)]
pub enum WiiDialog {
    Pair {
        step: WiiPairStep,
        /// Remotes that were connected when this opened.
        before: Vec<String>,
        index: usize,
    },
    /// One remote: what it is, and what can be done with it.
    Remote {
        address: String,
        index: usize,
    },
    Ask {
        ask: WiiAsk,
        index: usize,
    },
    /// Buttons, sticks, infrared, rumble and lights at work.
    Test {
        /// `None`: the one in use.
        address: Option<String>,
        index: usize,
        /// B has been held since (it leaves the page).
        leaving: Option<f64>,
    },
    Calibrate(WiiCalibration),
    /// Index into [`WII_HELP`].
    Help {
        index: usize,
    },
    /// One control of a profile.
    Control {
        profile: String,
        trigger: Trigger,
        index: usize,
    },
    /// What should it do? First the kind of action …
    Groups {
        change: WiiChange,
        index: usize,
    },
    /// … then the action.
    Actions {
        change: WiiChange,
        group: Group,
        index: usize,
    },
    /// "Press the button (or several) for this": the remote only listens.
    Press {
        change: WiiChange,
        action: WiiAction,
        down: ButtonSet,
        seen: ButtonSet,
        note: Option<&'static str>,
        index: usize,
    },
    /// This control, this action: conflicts, then save.
    Confirm {
        change: WiiChange,
        action: WiiAction,
        trigger: Trigger,
        index: usize,
    },
    Name {
        profile: String,
        /// Name of a copy, not of the profile itself.
        copy: bool,
        osk: Box<Osk>,
    },
}

/// A button in one of the dialogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WiiChoice {
    Cancel,
    Close,
    Done,
    Again,
    Help,
    Test,
    Calibrate,
    Connect,
    Disconnect,
    PairAgain,
    Find,
    Forget,
    ForgetAll,
    Rumble,
    Lights,
    Above,
    Below,
    Undo,
    ChangeAction,
    ChangeButton,
    Remove,
    Save,
    Replace,
    Move,
    KeepBoth,
    /// Pressed or held (the second one of a pair shows what it is now).
    When,
    Delete,
    Reset,
}

impl WiiChoice {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel",
            Self::Close => "Close",
            Self::Done => "Done",
            Self::Again => "Try again",
            Self::Help => "Help",
            Self::Test => "Test",
            Self::Calibrate => "Calibrate",
            Self::Connect => "Connect",
            Self::Disconnect => "Disconnect",
            Self::PairAgain => "Pair again",
            Self::Find => "Find it",
            Self::Forget => "Forget",
            Self::ForgetAll => "Forget and reset the buttons",
            Self::Rumble => "Rumble",
            Self::Lights => "Lights",
            Self::Above => Bar::Above.label(),
            Self::Below => Bar::Below.label(),
            Self::Undo => "Undo",
            Self::ChangeAction => "Do something else",
            Self::ChangeButton => "Use another button",
            Self::Remove => "Remove",
            Self::Save => "Save",
            Self::Replace => "Replace",
            Self::Move => "Move it here",
            Self::KeepBoth => "Keep both",
            Self::When => "When",
            Self::Delete => "Delete",
            Self::Reset => "Reset",
        }
    }

    /// Something is lost by it.
    pub fn is_danger(self) -> bool {
        matches!(
            self,
            Self::Forget | Self::ForgetAll | Self::Remove | Self::Delete | Self::Reset
        )
    }

    /// The one most people want here.
    pub fn is_primary(self) -> bool {
        matches!(
            self,
            Self::Done
                | Self::Again
                | Self::Connect
                | Self::Save
                | Self::Replace
                | Self::Move
                | Self::Test
        )
    }
}

impl WiiDialog {
    pub(super) fn index_mut(&mut self) -> Option<&mut usize> {
        match self {
            Self::Pair { index, .. }
            | Self::Remote { index, .. }
            | Self::Ask { index, .. }
            | Self::Test { index, .. }
            | Self::Help { index }
            | Self::Control { index, .. }
            | Self::Groups { index, .. }
            | Self::Actions { index, .. }
            | Self::Press { index, .. }
            | Self::Confirm { index, .. } => Some(index),
            Self::Calibrate(c) => Some(&mut c.index),
            Self::Name { .. } => None,
        }
    }

    /// Its buttons; empty for the lists and the keyboard.
    pub fn choices(&self, ctx: &ShellContext) -> Vec<WiiChoice> {
        use WiiChoice::*;
        match self {
            Self::Pair { step, .. } => match step {
                WiiPairStep::Searching | WiiPairStep::Connecting => vec![Cancel],
                WiiPairStep::Waking { .. } => vec![Cancel, PairAgain],
                WiiPairStep::Starting { .. } => vec![Close],
                WiiPairStep::Done { .. } => vec![Done, Test, Calibrate],
                WiiPairStep::Failed(_) => vec![Again, Help, Cancel],
            },
            Self::Remote { address, .. } => {
                let remotes = wii_remotes(ctx.sys);
                match remotes.iter().find(|r| r.address == *address) {
                    Some(r) if r.id.is_some() => vec![Test, Find, Disconnect, Forget, Close],
                    Some(r) if r.connected => vec![Disconnect, Forget, Close],
                    Some(r) if r.unpaired => vec![PairAgain, Forget, Close],
                    Some(_) => vec![Connect, PairAgain, Forget, Close],
                    None => vec![Close],
                }
            }
            Self::Ask { ask, .. } => match ask {
                WiiAsk::Forget(_) if own_buttons(&ctx.sys.wii.config) => {
                    vec![Cancel, Forget, ForgetAll]
                }
                WiiAsk::Forget(_) => vec![Cancel, Forget],
                WiiAsk::DeleteProfile(_) => vec![Cancel, Delete],
                WiiAsk::ResetProfile(_) | WiiAsk::ResetPointer => vec![Cancel, Reset],
            },
            Self::Test { .. } => vec![Rumble, Lights, Done],
            Self::Calibrate(c) => match c.step {
                CalibrationStep::Bar => vec![Above, Below, Cancel],
                CalibrationStep::Aim(_) => vec![Cancel],
                CalibrationStep::Check => vec![Done, Again, Undo],
            },
            Self::Control { .. } => vec![ChangeAction, ChangeButton, Remove, Cancel],
            Self::Press { .. } => vec![Cancel],
            Self::Confirm {
                change,
                action,
                trigger,
                ..
            } => {
                let found = conflicts(&ctx.sys.wii.config, change, action, *trigger);
                let mut v = if found.iter().any(|c| matches!(c, Conflict::Duplicate(_))) {
                    vec![Move, KeepBoth]
                } else if found.is_empty() {
                    vec![Save]
                } else {
                    vec![Replace]
                };
                // A control picked from the list is what it is.
                if change.control.is_none() {
                    v.push(When);
                }
                v.push(Cancel);
                v
            }
            Self::Help { .. } | Self::Groups { .. } | Self::Actions { .. } | Self::Name { .. } => {
                vec![]
            }
        }
    }
}

/// The user changed or added button profiles.
fn own_buttons(c: &Config) -> bool {
    c.profiles
        .iter()
        .any(|p| p.builtin().is_none() || p.is_changed())
}

/// The profile as a change finds it: a control that gives its action away is
/// free already.
fn before(config: &Config, change: &WiiChange, trigger: Trigger) -> Option<Profile> {
    let mut p = config.get(&change.profile)?.clone();
    if let Some(from) = change.moved_from.filter(|f| *f != trigger) {
        p.clear(from);
    }
    Some(p)
}

/// What stands in the way of giving `trigger` this action.
pub fn conflicts(
    config: &Config,
    change: &WiiChange,
    action: &WiiAction,
    trigger: Trigger,
) -> Vec<Conflict> {
    before(config, change, trigger).map_or_else(Vec::new, |p| p.conflicts(trigger, action))
}

/// The actions of a group; apps come from what is installed.
pub fn group_actions(group: Group, ctx: &ShellContext) -> Vec<WiiAction> {
    match group {
        Group::Apps => key_mapper_apps(ctx)
            .iter()
            .map(|a| WiiAction::Launch(a.entry.id.clone()))
            .collect(),
        g => g.actions(),
    }
}

// ---------------------------------------------------------------- effects

/// What the pages need from catostv-inputd while they are on the screen.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum WiiWatch {
    #[default]
    Off,
    /// What the remotes do right now.
    Live,
    /// The next buttons are an answer, not a command.
    Buttons,
    /// Everything goes to the test page.
    Test,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WiiEffect {
    /// New settings: use and save them.
    Save(Box<Config>),
    /// Look for a remote in pairing mode and connect it. The GUI stops the
    /// search when [`Shell::wii_pairing`] turns false.
    Pair,
    Rumble(Id),
    Lights(Id),
    /// Forget the profiles that were picked with the remote ("next profile").
    Unpick,
}

/// How long the test of the rumble motor is.
pub const RUMBLE_MS: u16 = 400;

/// How often a remote was asked to do something one can feel or see.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WiiTried {
    pub rumble: u32,
    pub lights: u32,
}

impl WiiTried {
    fn rumble(&mut self, id: Id) -> Effect {
        self.rumble += 1;
        Effect::Wii(WiiEffect::Rumble(id))
    }

    fn lights(&mut self, id: Id) -> Effect {
        self.lights += 1;
        Effect::Wii(WiiEffect::Lights(id))
    }

    fn both(&mut self, id: Id) -> Vec<Effect> {
        vec![self.rumble(id), self.lights(id)]
    }
}

fn change(ctx: &ShellContext, f: impl FnOnce(&mut Config)) -> Vec<Effect> {
    let old = &ctx.sys.wii.config;
    let mut new = old.clone();
    f(&mut new);
    if new == *old {
        vec![]
    } else {
        vec![Effect::Wii(WiiEffect::Save(Box::new(new)))]
    }
}

/// The value after (or before) `now`, round and round.
fn next<T: Clone + PartialEq>(all: &[T], now: &T, delta: i32) -> T {
    let n = all.len() as i32;
    let at = all.iter().position(|x| x == now);
    let i = at.map_or(0, |i| (i as i32 + delta).rem_euclid(n));
    all[i as usize].clone()
}

// ---------------------------------------------------------------- reducer

impl Shell {
    /// The Wii Remote page that is open (on top of a settings category).
    pub fn wii_page(&self) -> Option<&WiiPage> {
        self.wii_pages.last().map(|(page, _)| page)
    }

    /// How deep the open page is; tells one page from the next.
    pub fn wii_depth(&self) -> usize {
        self.wii_pages.len()
    }

    /// Title of the open page.
    pub fn wii_title(&self, ctx: &ShellContext, tr: Tr) -> Option<String> {
        Some(match self.wii_page()? {
            WiiPage::Main => tr("Wii Remote"),
            WiiPage::Pointer => tr("Pointer"),
            WiiPage::Buttons => tr("Buttons"),
            WiiPage::Profile(id) => ctx
                .sys
                .wii
                .config
                .get(id)
                .map_or_else(String::new, |p| profile_text(p, tr)),
            WiiPage::Apps => tr("Profiles for single apps"),
        })
    }

    pub(super) fn open_wii(&mut self, page: WiiPage) {
        self.wii_pages.push((page, self.settings_row));
        self.settings_row = 0;
        self.settings_kept = None;
        self.settings_editing = None;
    }

    /// Back to the page before, on the row that led here. False when no page
    /// was open.
    pub(super) fn close_wii(&mut self) -> bool {
        let Some((_, row)) = self.wii_pages.pop() else {
            return false;
        };
        self.settings_row = row;
        self.settings_kept = None;
        self.settings_editing = None;
        true
    }

    pub(super) fn activate_wii(&mut self, id: WiiRow, ctx: &ShellContext) -> Vec<Effect> {
        let config = &ctx.sys.wii.config;
        let here = match self.wii_page() {
            Some(WiiPage::Profile(id)) => id.clone(),
            _ => in_use(ctx.sys).id.clone(),
        };
        let dialog = match id {
            WiiRow::Open => {
                self.open_wii(WiiPage::Main);
                return vec![];
            }
            WiiRow::Pointer => {
                self.open_wii(WiiPage::Pointer);
                return vec![];
            }
            WiiRow::Buttons => {
                self.open_wii(WiiPage::Buttons);
                return vec![];
            }
            WiiRow::Apps => {
                self.open_wii(WiiPage::Apps);
                return vec![];
            }
            WiiRow::Profile(i) => {
                if let Some(p) = config.profiles.get(i) {
                    self.open_wii(WiiPage::Profile(p.id.clone()));
                }
                return vec![];
            }
            WiiRow::Pair => return self.pair_wii(ctx),
            WiiRow::Enabled => return change(ctx, |c| c.pointer.enabled = !c.pointer.enabled),
            WiiRow::InvertX => return change(ctx, |c| c.pointer.invert_x = !c.pointer.invert_x),
            WiiRow::InvertY => return change(ctx, |c| c.pointer.invert_y = !c.pointer.invert_y),
            WiiRow::Motion => return change(ctx, |c| c.pointer.motion = !c.pointer.motion),
            WiiRow::Feedback => return change(ctx, |c| c.pointer.feedback = !c.pointer.feedback),
            WiiRow::Use => {
                let effects = change(ctx, |c| c.profile = here);
                return match effects.is_empty() {
                    true => vec![Effect::Wii(WiiEffect::Unpick)],
                    false => effects,
                };
            }
            WiiRow::Sideways => {
                return change(ctx, |c| {
                    if let Some(p) = c.get_mut(&here) {
                        p.sideways = !p.sideways;
                    }
                });
            }
            WiiRow::Remote(i) => match wii_remotes(ctx.sys).get(i) {
                Some(r) => WiiDialog::Remote {
                    address: r.address.clone(),
                    index: 0,
                },
                None => return vec![],
            },
            WiiRow::Infrared => WiiDialog::Help {
                index: HELP_INFRARED,
            },
            WiiRow::Problem => WiiDialog::Help { index: HELP_DRIVER },
            WiiRow::Help => WiiDialog::Help { index: 0 },
            WiiRow::Test => WiiDialog::Test {
                address: None,
                index: 0,
                leaving: None,
            },
            WiiRow::Calibrate => WiiDialog::Calibrate(WiiCalibration::new(&config.pointer)),
            WiiRow::ResetPointer => WiiDialog::Ask {
                ask: WiiAsk::ResetPointer,
                index: 0,
            },
            WiiRow::Assign => WiiDialog::Groups {
                change: WiiChange {
                    profile: here,
                    control: None,
                    moved_from: None,
                },
                index: 0,
            },
            WiiRow::Control(i) => {
                let Some(trigger) = config.get(&here).and_then(|p| controls(p).get(i).copied())
                else {
                    return vec![];
                };
                WiiDialog::Control {
                    profile: here,
                    trigger,
                    index: 0,
                }
            }
            WiiRow::Rename | WiiRow::Duplicate => {
                let Some(p) = config.get(&here) else {
                    return vec![];
                };
                let copy = id == WiiRow::Duplicate;
                let mut osk = Osk::new(false, "Save");
                osk.set_text(&if copy {
                    copy_name(config, &profile_text(p, &self.tr))
                } else {
                    p.name.clone()
                });
                WiiDialog::Name {
                    profile: here,
                    copy,
                    osk: Box::new(osk),
                }
            }
            WiiRow::Reset => WiiDialog::Ask {
                ask: WiiAsk::ResetProfile(here),
                index: 0,
            },
            WiiRow::Delete => WiiDialog::Ask {
                ask: WiiAsk::DeleteProfile(here),
                index: 0,
            },
            // Changed with Left and Right.
            WiiRow::OffAfter
            | WiiRow::Bar
            | WiiRow::Speed
            | WiiRow::Smoothing
            | WiiRow::Jitter
            | WiiRow::DeadZone
            | WiiRow::Acceleration
            | WiiRow::Display
            | WiiRow::Look
            | WiiRow::Hand
            | WiiRow::Stick
            | WiiRow::App(_)
            // Nothing to press.
            | WiiRow::HandsOff
            | WiiRow::Heading(_) => return vec![],
        };
        self.overlays.push(Overlay::Wii(dialog));
        vec![]
    }

    /// Left/Right on a row that is being changed.
    pub(super) fn adjust_wii(&self, id: WiiRow, delta: i32, ctx: &ShellContext) -> Vec<Effect> {
        let d = delta.signum();
        let here = match self.wii_page() {
            Some(WiiPage::Profile(id)) => id.as_str(),
            _ => "",
        };
        change(ctx, |c| {
            let p = &mut c.pointer;
            if let Some(n) = level(p, id) {
                *n = (i32::from(*n) + d * AMOUNT_STEP).clamp(0, 100) as u8;
                return;
            }
            match id {
                WiiRow::OffAfter => c.off_after = next(&OFF_AFTER, &c.off_after, d),
                WiiRow::Look => p.look = p.look.cycle(d),
                WiiRow::Bar => {
                    p.bar = p.bar.other();
                    // Measured from the other side of the screen.
                    p.bounds = None;
                }
                WiiRow::Display => {
                    let mut all = vec![String::new()];
                    all.extend(ctx.video_outputs().map(|o| o.name.clone()));
                    p.display = next(&all, &p.display, d);
                }
                WiiRow::Hand => {
                    if let Some(p) = c.get_mut(here) {
                        p.hand = next(&Hand::ALL, &p.hand, d);
                    }
                }
                WiiRow::Stick => {
                    if let Some(p) = c.get_mut(here) {
                        p.stick = next(&StickUse::ALL, &p.stick, d);
                    }
                }
                WiiRow::App(i) => {
                    let Some(app) = key_mapper_apps(ctx).get(i).map(|a| a.entry.id.clone()) else {
                        return;
                    };
                    // The default first, then every profile.
                    let mut all = vec![None];
                    all.extend(c.profiles.iter().map(|p| Some(p.id.clone())));
                    match next(&all, &c.apps.get(&app).cloned(), d) {
                        Some(profile) => {
                            c.apps.insert(app, profile);
                        }
                        None => {
                            c.apps.remove(&app);
                        }
                    }
                }
                _ => {}
            }
        })
    }

    pub(super) fn pair_wii(&mut self, ctx: &ShellContext) -> Vec<Effect> {
        let bt = ctx.sys.bluetooth;
        if bt.available && !bt.powered {
            return vec![Effect::Toast("Turn Bluetooth on first".into())];
        }
        let step = if bt.available {
            WiiPairStep::Searching
        } else {
            WiiPairStep::Failed(PairError::NoAdapter)
        };
        let search = step == WiiPairStep::Searching;
        self.open_pairing(step, ctx);
        if search {
            vec![Effect::Wii(WiiEffect::Pair)]
        } else {
            vec![]
        }
    }

    fn open_pairing(&mut self, step: WiiPairStep, ctx: &ShellContext) {
        let status = ctx.sys.wii.status.as_ref();
        let before = status.map_or(&[][..], |s| &s.remotes);
        self.overlays.push(Overlay::Wii(WiiDialog::Pair {
            step,
            before: before.iter().map(|r| r.address.clone()).collect(),
            index: 0,
        }));
    }

    /// A paired Wii Remote was chosen in one of the lists of Bluetooth
    /// devices. It sleeps, and only its own buttons wake it: calling it, as
    /// other devices are, would fail after a while.
    pub(super) fn connect_wii(&mut self, address: String, ctx: &ShellContext) -> Vec<Effect> {
        if bt_unpaired(ctx.sys, &address) {
            return self.pair_wii(ctx);
        }
        self.open_pairing(WiiPairStep::Waking { address }, ctx);
        vec![]
    }

    pub(super) fn wii_len(&self, d: &WiiDialog, ctx: &ShellContext) -> usize {
        match d {
            WiiDialog::Help { .. } => WII_HELP.len(),
            WiiDialog::Groups { .. } => Group::ALL.len(),
            WiiDialog::Actions { group, .. } => group_actions(*group, ctx).len().max(1),
            WiiDialog::Name { .. } => 1,
            d => d.choices(ctx).len(),
        }
    }

    /// Every dialog of these pages is closed; the page stays.
    fn close_wii_dialogs(&mut self) {
        self.overlays.retain(|o| !matches!(o, Overlay::Wii(_)));
    }

    pub(super) fn handle_wii(&mut self, action: Action, ctx: &ShellContext) -> Vec<Effect> {
        let len = match self.overlays.last() {
            Some(Overlay::Wii(d)) => self.wii_len(d, ctx),
            _ => return vec![],
        };
        let Some(Overlay::Wii(dialog)) = self.overlays.last_mut() else {
            return vec![];
        };
        if let WiiDialog::Name { profile, copy, osk } = dialog {
            match osk.handle(action) {
                OskEvent::Submitted => {
                    let (profile, copy, name) = (profile.clone(), *copy, osk.text().to_string());
                    return self.name_wii(&profile, copy, &name, ctx);
                }
                OskEvent::Unhandled if action == Action::Back => {
                    self.overlays.pop();
                }
                _ => {}
            }
            return vec![];
        }
        if action == Action::Back {
            self.overlays.pop();
            return vec![];
        }
        let Some(index) = dialog.index_mut() else {
            return vec![];
        };
        match action {
            Action::Up | Action::Left => {
                *index = index.saturating_sub(1);
                return vec![];
            }
            Action::Down | Action::Right => {
                *index = (*index + 1).min(len.saturating_sub(1));
                return vec![];
            }
            Action::Ok | Action::OkLong => {}
            _ => return vec![],
        }
        let index = *index;
        let dialog = dialog.clone();
        match &dialog {
            WiiDialog::Groups { change, .. } => {
                if let Some(group) = Group::ALL.get(index).copied() {
                    // On what the control does now, if that is in here.
                    let now = change
                        .control
                        .and_then(|t| ctx.sys.wii.config.get(&change.profile)?.action_of(t));
                    let index = now
                        .and_then(|a| group_actions(group, ctx).iter().position(|x| x == a))
                        .unwrap_or(0);
                    self.overlays.push(Overlay::Wii(WiiDialog::Actions {
                        change: change.clone(),
                        group,
                        index,
                    }));
                }
                vec![]
            }
            WiiDialog::Actions { change, group, .. } => {
                if let Some(action) = group_actions(*group, ctx).get(index).cloned() {
                    self.overlays.push(Overlay::Wii(match change.control {
                        Some(trigger) => WiiDialog::Confirm {
                            change: change.clone(),
                            action,
                            trigger,
                            index: 0,
                        },
                        None => WiiDialog::Press {
                            change: change.clone(),
                            action,
                            down: ButtonSet::EMPTY,
                            seen: ButtonSet::EMPTY,
                            note: None,
                            index: 0,
                        },
                    }));
                }
                vec![]
            }
            d => match d.choices(ctx).get(index).copied() {
                Some(choice) => self.choose_wii(&dialog, choice, ctx),
                None => vec![],
            },
        }
    }

    fn choose_wii(
        &mut self,
        dialog: &WiiDialog,
        choice: WiiChoice,
        ctx: &ShellContext,
    ) -> Vec<Effect> {
        use WiiChoice as C;
        let status = ctx.sys.wii.status.as_ref();
        match (dialog, choice) {
            (_, C::Cancel | C::Close | C::Done) => {
                self.overlays.pop();
                vec![]
            }
            (WiiDialog::Pair { step, .. }, C::Help) => {
                let index = match step {
                    WiiPairStep::Failed(e) => help_for(*e),
                    _ => 0,
                };
                self.overlays.push(Overlay::Wii(WiiDialog::Help { index }));
                vec![]
            }
            (WiiDialog::Pair { .. }, C::Again | C::PairAgain) => {
                self.overlays.pop();
                self.pair_wii(ctx)
            }
            (WiiDialog::Pair { step, .. }, C::Test) => {
                let address = match step {
                    WiiPairStep::Done { address } => Some(address.clone()),
                    _ => None,
                };
                self.overlays.pop();
                self.overlays.push(Overlay::Wii(WiiDialog::Test {
                    address,
                    index: 0,
                    leaving: None,
                }));
                vec![]
            }
            (WiiDialog::Pair { .. }, C::Calibrate) => {
                self.overlays.pop();
                self.overlays
                    .push(Overlay::Wii(WiiDialog::Calibrate(WiiCalibration::new(
                        &ctx.sys.wii.config.pointer,
                    ))));
                vec![]
            }

            (WiiDialog::Remote { address, .. }, C::Test) => {
                self.overlays.push(Overlay::Wii(WiiDialog::Test {
                    address: Some(address.clone()),
                    index: 0,
                    leaving: None,
                }));
                vec![]
            }
            (WiiDialog::Remote { address, .. }, C::Find) => {
                match status.and_then(|s| s.by_address(address)) {
                    Some(r) => self.wii_tried.both(r.id),
                    None => vec![],
                }
            }
            (WiiDialog::Remote { address, .. }, C::Connect) => {
                self.overlays.pop();
                self.connect_wii(address.clone(), ctx)
            }
            (WiiDialog::Remote { address, .. }, C::Disconnect) => {
                self.overlays.pop();
                vec![Effect::BtDisconnect(address.clone())]
            }
            (WiiDialog::Remote { .. }, C::PairAgain) => {
                self.overlays.pop();
                self.pair_wii(ctx)
            }
            (WiiDialog::Remote { address, .. }, C::Forget) => {
                self.overlays.push(Overlay::Wii(WiiDialog::Ask {
                    ask: WiiAsk::Forget(address.clone()),
                    index: 0,
                }));
                vec![]
            }

            (WiiDialog::Ask { ask, .. }, _) => self.answer_wii(ask, choice, ctx),

            (WiiDialog::Test { address, .. }, C::Rumble | C::Lights) => {
                match test_remote(status, address.as_deref()) {
                    Some(r) if choice == C::Rumble => vec![self.wii_tried.rumble(r.id)],
                    Some(r) => vec![self.wii_tried.lights(r.id)],
                    None => vec![],
                }
            }

            (WiiDialog::Calibrate(_), C::Above | C::Below | C::Again) => {
                if let Some(Overlay::Wii(WiiDialog::Calibrate(c))) = self.overlays.last_mut() {
                    match choice {
                        C::Above => c.bar = Bar::Above,
                        C::Below => c.bar = Bar::Below,
                        _ => {}
                    }
                    c.aim_at(0, None);
                }
                vec![]
            }
            (WiiDialog::Calibrate(c), C::Undo) => {
                self.overlays.pop();
                let (bar, bounds) = (c.before.bar, c.before.bounds);
                change(ctx, |new| {
                    new.pointer.bar = bar;
                    new.pointer.bounds = bounds;
                })
            }

            (
                WiiDialog::Control {
                    profile, trigger, ..
                },
                _,
            ) => self.change_control(profile, *trigger, choice, ctx),

            (WiiDialog::Confirm { .. }, C::When) => {
                if let Some(Overlay::Wii(WiiDialog::Confirm { trigger, index, .. })) =
                    self.overlays.last_mut()
                {
                    trigger.hold = !trigger.hold;
                    // Stay on this button: others may come or go before it.
                    *index = usize::MAX;
                }
                self.stay_on(C::When, ctx);
                vec![]
            }
            (
                WiiDialog::Confirm {
                    change: what,
                    action,
                    trigger,
                    ..
                },
                C::Save | C::Replace | C::Move | C::KeepBoth,
            ) => {
                let config = &ctx.sys.wii.config;
                self.close_wii_dialogs();
                let Some(mut p) = before(config, what, *trigger) else {
                    return vec![];
                };
                p.assign(*trigger, action.clone(), choice != C::Move);
                // The page is still open: on to the control that changed.
                if let Some(i) = controls(&p).iter().position(|t| t == trigger)
                    && matches!(self.wii_page(), Some(WiiPage::Profile(_)))
                {
                    let id = RowId::Wii(WiiRow::Control(i));
                    self.settings_kept = Some((self.settings_cat, id, self.settings_row));
                }
                change(ctx, |c| {
                    if let Some(old) = c.get_mut(&p.id.clone()) {
                        *old = p;
                    }
                })
            }
            _ => vec![],
        }
    }

    /// Focus `choice` of the open dialog.
    fn stay_on(&mut self, choice: WiiChoice, ctx: &ShellContext) {
        if let Some(Overlay::Wii(d)) = self.overlays.last_mut() {
            let at = d.choices(ctx).iter().position(|c| *c == choice);
            if let Some(index) = d.index_mut() {
                *index = at.unwrap_or(0);
            }
        }
    }

    fn answer_wii(&mut self, ask: &WiiAsk, choice: WiiChoice, ctx: &ShellContext) -> Vec<Effect> {
        self.close_wii_dialogs();
        match ask {
            WiiAsk::Forget(address) => {
                let mut out = vec![Effect::BtForget(address.clone())];
                if choice == WiiChoice::ForgetAll {
                    out.extend(change(ctx, |c| {
                        c.profiles = builtins();
                        c.profile = Builtin::Standard.id().into();
                        c.apps.clear();
                    }));
                }
                out
            }
            WiiAsk::DeleteProfile(id) => {
                self.close_wii();
                change(ctx, |c| {
                    c.delete(id);
                })
            }
            WiiAsk::ResetProfile(id) => change(ctx, |c| {
                if let Some(p) = c.get_mut(id) {
                    p.reset();
                }
            }),
            WiiAsk::ResetPointer => change(ctx, |c| c.pointer = PointerSettings::default()),
        }
    }

    fn change_control(
        &mut self,
        profile: &str,
        trigger: Trigger,
        choice: WiiChoice,
        ctx: &ShellContext,
    ) -> Vec<Effect> {
        let Some(p) = ctx.sys.wii.config.get(profile) else {
            return vec![];
        };
        let what = |control, moved_from| WiiChange {
            profile: profile.to_string(),
            control,
            moved_from,
        };
        match choice {
            WiiChoice::ChangeAction => {
                let now = p.action_of(trigger);
                let index = Group::ALL
                    .iter()
                    .position(|g| now.is_some_and(|a| group_actions(*g, ctx).contains(a)))
                    .unwrap_or(0);
                self.overlays.push(Overlay::Wii(WiiDialog::Groups {
                    change: what(Some(trigger), None),
                    index,
                }));
                vec![]
            }
            WiiChoice::ChangeButton => {
                let Some(action) = p.action_of(trigger).cloned() else {
                    return vec![];
                };
                self.overlays.push(Overlay::Wii(WiiDialog::Press {
                    change: what(None, Some(trigger)),
                    action,
                    down: ButtonSet::EMPTY,
                    seen: ButtonSet::EMPTY,
                    note: None,
                    index: 0,
                }));
                vec![]
            }
            WiiChoice::Remove => {
                self.close_wii_dialogs();
                let mut after = p.clone();
                after.clear(trigger);
                let lost_home = p.reaches_home() && !after.reaches_home();
                let mut out = change(ctx, |c| {
                    if let Some(p) = c.get_mut(profile) {
                        *p = after;
                    }
                });
                if lost_home {
                    out.push(Effect::Toast("Holding Home still opens Home".into()));
                }
                out
            }
            _ => vec![],
        }
    }

    /// A name was typed for a profile, or for a copy of it.
    fn name_wii(&mut self, id: &str, copy: bool, name: &str, ctx: &ShellContext) -> Vec<Effect> {
        if clean_name(name).is_none() {
            return vec![Effect::Toast("Type a name".into())];
        }
        self.overlays.pop();
        if !copy {
            return change(ctx, |c| {
                c.rename(id, name);
            });
        }
        let mut new = None;
        let out = change(ctx, |c| new = c.duplicate(id, name));
        match new {
            Some(id) => {
                // Back from the copy leads to the list of profiles.
                match self.wii_pages.last_mut() {
                    Some((page @ WiiPage::Profile(_), _)) => *page = WiiPage::Profile(id),
                    _ => self.open_wii(WiiPage::Profile(id)),
                }
                self.settings_row = 0;
                self.settings_kept = None;
                out
            }
            None => vec![Effect::Toast(
                "Too many profiles of your own. Delete one first.".into(),
            )],
        }
    }

    // ------------------------------------------------ from the remote

    /// What the GUI should ask catostv-inputd for right now.
    pub fn wii_watch(&self, sys: &SystemSnapshot) -> WiiWatch {
        if self.volume.is_some() {
            return WiiWatch::Off;
        }
        match self.overlay() {
            Some(Overlay::Wii(d)) => match d {
                WiiDialog::Press { .. } => WiiWatch::Buttons,
                WiiDialog::Calibrate(c) if matches!(c.step, CalibrationStep::Aim(_)) => {
                    WiiWatch::Buttons
                }
                WiiDialog::Test { .. } => WiiWatch::Test,
                WiiDialog::Pair { .. }
                | WiiDialog::Remote { .. }
                | WiiDialog::Help { .. }
                | WiiDialog::Calibrate(_) => WiiWatch::Live,
                _ => WiiWatch::Off,
            },
            None if self.page == Page::Settings
                && self.wii_page() == Some(&WiiPage::Main)
                && main_remote(sys).is_some() =>
            {
                WiiWatch::Live
            }
            _ => WiiWatch::Off,
        }
    }

    /// The search for a new remote is wanted.
    pub fn wii_pairing(&self) -> bool {
        self.overlays.iter().any(|o| {
            matches!(
                o,
                Overlay::Wii(WiiDialog::Pair {
                    step: WiiPairStep::Searching | WiiPairStep::Connecting,
                    ..
                })
            )
        })
    }

    pub fn on_wii_pair(&mut self, event: PairEvent) {
        for o in &mut self.overlays {
            if let Overlay::Wii(WiiDialog::Pair { step, index, .. }) = o
                && matches!(step, WiiPairStep::Searching | WiiPairStep::Connecting)
            {
                *index = 0;
                *step = match event {
                    PairEvent::Found => WiiPairStep::Connecting,
                    PairEvent::Connected(ref address) => WiiPairStep::Starting {
                        address: address.clone(),
                        since: None,
                    },
                    PairEvent::Failed(e) => WiiPairStep::Failed(e),
                };
            }
        }
    }

    /// A button went down or up while a dialog is listening.
    pub fn on_wii_button(&mut self, b: Button, pressed: bool, ctx: &ShellContext) -> Vec<Effect> {
        match self.overlays.last_mut() {
            Some(Overlay::Wii(WiiDialog::Press {
                change,
                action,
                down,
                seen,
                note,
                ..
            })) => {
                if pressed {
                    down.insert(b);
                    seen.insert(b);
                    *note = None;
                    return vec![];
                }
                // Let go of something pressed before this was asked?
                let ours = down.contains(b);
                down.remove(b);
                if !ours || !down.is_empty() {
                    return vec![];
                }
                let buttons = std::mem::take(seen);
                if buttons.len() > 3 {
                    *note = Some("No more than three buttons at once");
                } else if buttons.part().is_none() {
                    *note = Some("Use buttons of one controller");
                } else {
                    let next = WiiDialog::Confirm {
                        change: change.clone(),
                        action: action.clone(),
                        trigger: Trigger {
                            buttons: meant(buttons, &change.profile, ctx.sys),
                            // Something moved to another button stays a long
                            // press if it was one.
                            hold: change.moved_from.is_some_and(|t| t.hold),
                        },
                        index: 0,
                    };
                    self.overlays.push(Overlay::Wii(next));
                }
                vec![]
            }
            Some(Overlay::Wii(WiiDialog::Test { address, index, .. })) if pressed => {
                let status = ctx.sys.wii.status.as_ref();
                let Some(r) = test_remote(status, address.as_deref()) else {
                    return vec![];
                };
                match b {
                    Button::One => {
                        *index = 0;
                        vec![self.wii_tried.rumble(r.id)]
                    }
                    Button::Two => {
                        *index = 1;
                        vec![self.wii_tried.lights(r.id)]
                    }
                    _ => vec![],
                }
            }
            Some(Overlay::Wii(WiiDialog::Calibrate(c))) if pressed => {
                let CalibrationStep::Aim(target) = c.step else {
                    return vec![];
                };
                match b {
                    Button::A => self.take_aim(target, ctx),
                    Button::B if target > 0 => {
                        c.aim_at(target - 1, None);
                        vec![]
                    }
                    Button::B | Button::Home => {
                        self.overlays.pop();
                        vec![]
                    }
                    _ => vec![],
                }
            }
            _ => vec![],
        }
    }

    /// A was pressed at a calibration target.
    fn take_aim(&mut self, target: usize, ctx: &ShellContext) -> Vec<Effect> {
        let Some(Overlay::Wii(WiiDialog::Calibrate(c))) = self.overlays.last_mut() else {
            return vec![];
        };
        let Some(aim) = c.steady() else {
            c.note = Some("No IR signal detected. Point at the target.");
            return vec![];
        };
        c.aims.push(aim);
        let Ok(aims) = <[Aim; 4]>::try_from(&c.aims[..]) else {
            c.aim_at(target + 1, None);
            return vec![];
        };
        let Some(bounds) = calibrate(c.bar, aims) else {
            c.aim_at(
                0,
                Some("That didn't fit. Once more, from the first target."),
            );
            return vec![];
        };
        c.step = CalibrationStep::Check;
        c.note = None;
        c.index = 0;
        let bar = c.bar;
        change(ctx, |new| {
            new.pointer.bar = bar;
            new.pointer.bounds = Some(bounds);
        })
    }

    /// The status was read again (`now` in seconds, any clock).
    pub fn on_wii_status(&mut self, now: f64, sys: &SystemSnapshot) {
        let status = sys.wii.status.as_ref();
        match self.overlays.last_mut() {
            Some(Overlay::Wii(WiiDialog::Pair {
                step,
                before,
                index,
            })) => {
                let here = |address: &str| status.and_then(|s| s.by_address(address));
                let next = match step {
                    WiiPairStep::Waking { address } => here(address),
                    // One that is known already may come back by itself.
                    WiiPairStep::Searching => {
                        status.and_then(|s| s.remotes.iter().find(|r| !before.contains(&r.address)))
                    }
                    WiiPairStep::Starting { address, since } => {
                        let since = *since.get_or_insert(now);
                        let r = here(address);
                        if r.is_none() && now - since > DRIVER_SECS {
                            *step = WiiPairStep::Failed(PairError::NoDriver);
                            *index = 0;
                            return;
                        }
                        r
                    }
                    _ => None,
                };
                if let Some(r) = next {
                    *step = WiiPairStep::Done {
                        address: r.address.clone(),
                    };
                    *index = 0;
                }
            }
            Some(Overlay::Wii(WiiDialog::Calibrate(c)))
                if matches!(c.step, CalibrationStep::Aim(_)) =>
            {
                match status.and_then(Status::main).and_then(|r| r.aim) {
                    Some(aim) => {
                        if c.recent.len() == AIM_SAMPLES {
                            c.recent.remove(0);
                        }
                        c.recent.push(aim);
                    }
                    None => c.recent.clear(),
                }
            }
            Some(Overlay::Wii(WiiDialog::Test {
                address, leaving, ..
            })) => {
                let held = test_remote(status, address.as_deref())
                    .is_some_and(|r| r.buttons.contains(Button::B));
                if !held {
                    *leaving = None;
                } else if now - *leaving.get_or_insert(now) >= LEAVE_TEST_SECS {
                    self.overlays.pop();
                }
            }
            _ => {}
        }
    }
}

/// What the search on Home's Search page finds of these pages, by the title
/// of the row.
pub const SEARCHABLE: [(WiiRow, &str); 6] = [
    (WiiRow::Pair, "Connect a Wii Remote"),
    (WiiRow::Test, "Test the Wii Remote"),
    (WiiRow::Pointer, "Wii Remote pointer"),
    (WiiRow::Calibrate, "Calibrate the Wii Remote's pointer"),
    (WiiRow::Bar, "Position of the sensor bar"),
    (WiiRow::Buttons, "Wii Remote buttons"),
];

impl Shell {
    /// Settings → Bluetooth is open: on to a row of these pages, found with
    /// the search.
    pub(super) fn open_wii_at(&mut self, id: WiiRow, ctx: &ShellContext) {
        let at = |s: &Self, id: WiiRow| {
            let rows = s.settings_rows(ctx);
            rows.iter().position(|r| r.id == RowId::Wii(id))
        };
        let mut way = vec![WiiRow::Open];
        if matches!(id, WiiRow::Calibrate | WiiRow::Bar) {
            way.push(WiiRow::Pointer);
        }
        for step in way {
            self.settings_row = at(self, step).unwrap_or(0);
            self.activate_wii(step, ctx);
        }
        self.settings_row = at(self, id).unwrap_or(0);
    }
}

/// The remote a test page shows.
pub fn test_remote<'a>(status: Option<&'a Status>, address: Option<&str>) -> Option<&'a Remote> {
    let status = status?;
    match address {
        Some(a) => status.by_address(a),
        None => status.main(),
    }
}

/// "Standard" → "Standard 2", or the next free number.
fn copy_name(config: &Config, name: &str) -> String {
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit()).trim();
    let stem: String = stem.chars().take(MAX_NAME - 3).collect();
    (2..)
        .map(|n| format!("{stem} {n}"))
        .find(|n| config.profiles.iter().all(|p| p.name != *n))
        .unwrap_or_default()
}
