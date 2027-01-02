//! Every page and dialog of the Wii Remote, reached as a person would reach
//! it, and drawn in every language.
//!
//! `CATOSTV_PICTURES=/tmp/wii cargo test -p catostv --lib ui::wii` leaves a
//! picture of each.

use crate::i18n::trial;
use crate::ui::preview::{Stage, view, view_over};
use crate::ui::shell::{self as screen, ShellView};
use crate::widgets;
use catostv_core::apps::{AppEntry, AppSource};
use catostv_core::audio::VolumeState;
use catostv_core::bluetooth::{BluetoothStatus, Device, DeviceInfo};
use catostv_core::display::DisplayPrefs;
use catostv_core::fin;
use catostv_core::input::Action::{self, *};
use catostv_core::ipc::ShellCommand;
use catostv_core::prefs::{ACCENTS, UiPrefs};
use catostv_core::settings::{AppView, Category, RowId, ShellContext, SystemSnapshot};
use catostv_core::shell::wii::*;
use catostv_core::shell::{Effect, Overlay, Page, QUICK_ITEMS, QuickApp, Shell, Target};
use catostv_core::wiimote::action::{Action as WiiAction, Group, PadButton};
use catostv_core::wiimote::bindings::Trigger;
use catostv_core::wiimote::button::{Button, ButtonSet};
use catostv_core::wiimote::device::{Extension, Kind};
use catostv_core::wiimote::pairing::{PairError, PairEvent};
use catostv_core::wiimote::pointer::Aim;
use catostv_core::wiimote::profile::StickUse;
use catostv_core::wiimote::status::{
    CameraState, Infrared, LIGHTS_RUN, LIGHTS_STEP, Remote, Status,
};

use std::collections::BTreeSet;

const MAC: &str = "00:1F:32:AA:BB:CC";

struct World {
    shell: Shell,
    apps: Vec<AppView>,
    sys: SystemSnapshot,
    prefs: UiPrefs,
    display: DisplayPrefs,
    media: fin::Media,
}

impl World {
    /// Bluetooth on, the service running, no remote yet.
    fn new() -> Self {
        let apps = [
            ("Jellyfin", "media", "violet"),
            ("Firefox", "browser", "orange"),
        ]
        .into_iter()
        .map(|(name, icon, accent)| AppView {
            entry: AppEntry {
                id: name.to_lowercase(),
                name: name.into(),
                subtitle: String::new(),
                icon: icon.into(),
                accent: accent.into(),
                command: name.to_lowercase(),
                singleton: true,
                icon_path: None,
                source: AppSource::Configured,
            },
            installed: true,
            running: false,
        })
        .collect();
        let mut w = Self {
            shell: Shell::speaking(crate::i18n::tr),
            apps,
            sys: SystemSnapshot {
                appliance: true,
                wifi_on: Some(true),
                bluetooth: BluetoothStatus {
                    available: true,
                    powered: true,
                },
                ..SystemSnapshot::default()
            },
            prefs: UiPrefs::default(),
            display: DisplayPrefs::default(),
            media: fin::Media::default(),
        };
        w.sys.wii.status = Some(Status {
            pid: 1,
            driver: true,
            pointer: true,
            keys: true,
            remotes: vec![],
        });
        w
    }

    /// … and one connected, in use.
    fn connected() -> Self {
        let mut w = Self::new();
        w.paired(true);
        w.status().remotes.push(Remote {
            id: 1,
            address: MAC.to_lowercase(),
            kind: Kind::RemotePlus,
            battery: Some(3),
            extension: Extension::Nunchuk,
            motionplus: true,
            rumble: true,
            lights: true,
            camera: CameraState::On,
            dots: vec![(410, 470), (650, 455)],
            bar: true,
            aim: Some(Aim { x: 0.1, y: 0.2 }),
            roll: -3.6,
            profile: "standard".into(),
            owner: true,
            ..Remote::default()
        });
        w
    }

    fn paired(&mut self, connected: bool) {
        let name = "Nintendo RVL-CNT-01-TR".to_string();
        self.sys.bt_devices = vec![Device {
            address: MAC.into(),
            name: name.clone(),
        }];
        self.sys.bt_details = vec![DeviceInfo {
            address: MAC.into(),
            name,
            paired: true,
            connected,
            ..DeviceInfo::default()
        }];
    }

    fn status(&mut self) -> &mut Status {
        self.sys.wii.status.as_mut().unwrap()
    }

    fn remote(&mut self) -> &mut Remote {
        &mut self.status().remotes[0]
    }

    /// The sensor bar is off, or out of sight.
    fn no_bar(&mut self) {
        let r = self.remote();
        r.dots.clear();
        r.bar = false;
        r.aim = None;
    }

    fn ctx(&self) -> ShellContext<'_> {
        ShellContext {
            media: &self.media,
            running: &catostv_core::running::NOTHING,
            apps: &self.apps,
            sys: &self.sys,
            prefs: &self.prefs,
            display: &self.display,
        }
    }

    /// What the state machine wants, without the state machine in the way.
    fn with(&mut self, f: impl FnOnce(&mut Shell, &ShellContext) -> Vec<Effect>) {
        let mut shell = std::mem::take(&mut self.shell);
        let effects = f(&mut shell, &self.ctx());
        for e in effects {
            if let Effect::Wii(WiiEffect::Save(c)) = e {
                self.sys.wii.config = *c;
            }
        }
        shell.clamp(&self.ctx());
        self.shell = shell;
    }

    fn go(&mut self, actions: &[Action]) {
        for a in actions {
            self.with(|s, ctx| s.handle(*a, ctx));
        }
    }

    fn at(&self, id: WiiRow) -> usize {
        let rows = self.shell.settings_rows(&self.ctx());
        rows.iter()
            .position(|r| r.id == RowId::Wii(id))
            .unwrap_or_else(|| panic!("no {id:?} in {rows:#?}"))
    }

    fn ok_on(mut self, id: WiiRow) -> Self {
        self.shell.settings_row = self.at(id);
        self.go(&[Ok]);
        self
    }

    fn choose(mut self, choice: WiiChoice) -> Self {
        let choices = self.dialog().choices(&self.ctx());
        let at = choices.iter().position(|c| *c == choice);
        let at = at.unwrap_or_else(|| panic!("no {choice:?} in {choices:?}"));
        self.go(&[Up; 8]);
        self.go(&vec![Down; at]);
        self.go(&[Ok]);
        self
    }

    fn dialog(&self) -> &WiiDialog {
        match self.shell.overlay() {
            Some(Overlay::Wii(d)) => d,
            o => panic!("no dialog of these pages: {o:?}"),
        }
    }

    /// Settings → Bluetooth → Wii Remote.
    fn open(mut self) -> Self {
        self.with(|s, _| s.handle_ipc(ShellCommand::Settings));
        let at = Category::ALL.iter().position(|c| *c == Category::Bluetooth);
        self.shell.settings_cat = at.unwrap();
        self.go(&[Right]);
        self.ok_on(WiiRow::Open)
    }

    fn pair(self) -> Self {
        self.open().ok_on(WiiRow::Pair)
    }

    fn event(mut self, e: PairEvent) -> Self {
        self.shell.on_wii_pair(e);
        self
    }

    fn time(mut self, now: f64) -> Self {
        self.shell.on_wii_status(now, &self.sys);
        self
    }

    fn button(mut self, buttons: &[Button], pressed: bool) -> Self {
        for b in buttons {
            self.with(|s, ctx| s.on_wii_button(*b, pressed, ctx));
        }
        self
    }

    fn tap(self, buttons: &[Button]) -> Self {
        self.button(buttons, true).button(buttons, false)
    }

    /// "Set up a button" in a profile, up to "press the button for this".
    fn assign(self, profile: usize, group: Group, action: &WiiAction) -> Self {
        let mut w = self
            .open()
            .ok_on(WiiRow::Buttons)
            .ok_on(WiiRow::Profile(profile))
            .ok_on(WiiRow::Assign);
        let at = Group::ALL.iter().position(|g| *g == group).unwrap();
        w.go(&vec![Down; at]);
        w.go(&[Ok]);
        let all = group_actions(group, &w.ctx());
        let at = all.iter().position(|a| a == action).unwrap();
        w.go(&vec![Down; at]);
        w.go(&[Ok]);
        w
    }

    fn view<R>(&self, now: f64, f: impl FnOnce(&ShellView) -> R) -> R {
        view(&self.shell, &self.ctx(), now, f)
    }
}

/// Everything there is to see.
fn scenes(mut show: impl FnMut(&str, World)) {
    use Button as B;

    // Pages.
    let mut w = World::connected().open();
    w.go(&[Back]);
    show("page-bluetooth", w);
    show("page-main-none", World::new().open());
    let mut w = World::new();
    w.status().driver = false;
    w.paired(false);
    show("page-main-problem", w.open());
    show("page-main", World::connected().open());
    let mut w = World::connected();
    w.no_bar();
    show("page-main-no-ir", w.open());
    show(
        "page-pointer",
        World::connected().open().ok_on(WiiRow::Pointer),
    );
    let mut w = World::connected().open().ok_on(WiiRow::Pointer);
    w.shell.settings_row = w.at(WiiRow::Look);
    show("page-pointer-end", w);
    show(
        "page-buttons",
        World::connected().open().ok_on(WiiRow::Buttons),
    );
    let profile = |n| {
        let w = World::connected().open().ok_on(WiiRow::Buttons);
        w.ok_on(WiiRow::Profile(n))
    };
    for n in 0..5 {
        show(&format!("page-profile-{n}"), profile(n));
    }
    let mut w = profile(0);
    w.shell.settings_row = w.at(WiiRow::Duplicate);
    show("page-profile-end", w);
    // The remote was switched to another one.
    let switched = || {
        let mut w = World::connected();
        w.remote().profile = "pointer".into();
        w.remote().switched = true;
        w.open().ok_on(WiiRow::Buttons)
    };
    show("page-buttons-switched", switched());
    show("page-profile-default", switched().ok_on(WiiRow::Profile(0)));
    // A copy is named in the language of the screen.
    show("name-of-a-copy", profile(2).ok_on(WiiRow::Duplicate));
    show(
        "page-apps",
        World::connected()
            .open()
            .ok_on(WiiRow::Buttons)
            .ok_on(WiiRow::Apps),
    );

    // Connecting.
    show("pair-searching", World::new().pair());
    show(
        "pair-connecting",
        World::new().pair().event(PairEvent::Found),
    );
    let mut w = World::new()
        .pair()
        .event(PairEvent::Connected(MAC.into()))
        .time(1.0);
    show(
        "pair-starting",
        World {
            shell: std::mem::take(&mut w.shell),
            ..World::new()
        },
    );
    w.shell = World::new()
        .pair()
        .event(PairEvent::Connected(MAC.into()))
        .shell;
    w.status().remotes = World::connected().status().remotes.clone();
    show("pair-done", w.time(2.0));
    for (i, e) in PairError::ALL.into_iter().enumerate() {
        show(
            &format!("pair-failed-{i}"),
            World::new().pair().event(PairEvent::Failed(e)),
        );
    }
    let mut asleep = World::new();
    asleep.paired(false);
    show(
        "pair-waking",
        asleep
            .open()
            .ok_on(WiiRow::Remote(0))
            .choose(WiiChoice::Connect),
    );

    // One remote.
    let sheet = |w: World| w.open().ok_on(WiiRow::Remote(0));
    show("remote", sheet(World::connected()));
    let mut w = World::connected();
    w.remote().extension = Extension::Classic;
    w.remote().battery = None;
    w.no_bar();
    show("remote-classic", sheet(w));
    let mut w = World::connected();
    w.status().remotes.clear();
    show("remote-no-driver", sheet(w));
    let mut w = World::new();
    w.paired(false);
    show("remote-known", sheet(w));
    let mut w = World::new();
    w.paired(false);
    w.sys.bt_details[0].paired = false;
    show("remote-unpaired", sheet(w));
    show(
        "ask-forget",
        sheet(World::connected()).choose(WiiChoice::Forget),
    );
    let mut own = profile(0).ok_on(WiiRow::Duplicate);
    // The keyboard's own way to finish.
    for ch in "Couch".chars() {
        own.go(&[Char(ch)]);
    }
    show(
        "name",
        World {
            shell: own.shell.clone(),
            ..World::connected()
        },
    );

    // Testing.
    let test = |w: World| w.open().ok_on(WiiRow::Test);
    let mut w = World::connected();
    w.remote().buttons = ButtonSet::of(&[B::A, B::B, B::Left, B::C]);
    w.remote().sticks[0] = (0.7, -0.4);
    show("test", test(w));
    let mut w = World::connected();
    w.remote().extension = Extension::None;
    w.no_bar();
    w.remote().battery = Some(1);
    show("test-no-ir", test(w));
    let mut w = World::connected();
    w.remote().extension = Extension::Classic;
    w.remote().buttons = ButtonSet::of(&[B::ClassicX, B::ClassicZl, B::ClassicDown]);
    w.remote().sticks = [(-0.9, 0.2), (0.0, 1.0)];
    show("test-classic", test(w).button(&[B::B], true).time(1.0));
    for (name, choice) in [("rumble", WiiChoice::Rumble), ("lights", WiiChoice::Lights)] {
        // The driver has said that it cannot.
        let mut w = test(World::connected()).choose(choice);
        w.no_bar();
        w.remote().rumble = false;
        w.remote().lights = false;
        show(&format!("test-no-{name}"), w);
    }
    let mut w = test(World::connected());
    w.status().remotes.clear();
    show("test-gone", w);

    // Calibrating.
    let calibrate = || {
        let w = World::connected().open().ok_on(WiiRow::Pointer);
        w.ok_on(WiiRow::Calibrate)
    };
    show("calibrate-bar", calibrate());
    let aim = |mut w: World, at: usize| {
        let bar = catostv_core::wiimote::config::Bar::Above;
        let (x, y) = catostv_core::wiimote::pointer::targets(bar)[at];
        // A room where the picture is half as wide as the camera sees.
        w.remote().aim = Some(Aim {
            x: (x - 0.5) * 0.4,
            y: (y - 0.5) * 0.24 + 0.2,
        });
        for k in 0..12 {
            w = w.time(10.0 + f64::from(k) * 0.03);
        }
        w
    };
    let first = aim(calibrate().choose(WiiChoice::Above), 0);
    show("calibrate-aim-1", first);
    let mut w = calibrate().choose(WiiChoice::Above);
    w.no_bar();
    show("calibrate-aim-no-ir", w.tap(&[B::A]));
    // The other three are done from the first one on.
    let done = |n: usize| {
        (0..n).fold(calibrate().choose(WiiChoice::Above), |w, k| {
            aim(w, k).tap(&[B::A])
        })
    };
    show("calibrate-aim-2", done(1));
    show("calibrate-aim-4", done(3));
    let mut w = calibrate().choose(WiiChoice::Below);
    w.no_bar();
    show("calibrate-aim-below", w);
    show("calibrate-check", done(4));
    show("ask-reset-pointer", {
        let mut w = World::connected();
        w.sys.wii.config.pointer.invert_x = true;
        w.open().ok_on(WiiRow::Pointer).ok_on(WiiRow::ResetPointer)
    });

    // Help.
    for n in 0..WII_HELP.len() {
        let mut w = World::connected().open().ok_on(WiiRow::Help);
        w.go(&vec![Down; n]);
        show(&format!("help-{n}"), w);
    }
    let mut w = World::new();
    w.sys.bluetooth.powered = false;
    w.sys.wii.status = None;
    show("help-nothing-works", w.open().ok_on(WiiRow::Help));

    // Buttons.
    show("control", profile(0).ok_on(WiiRow::Control(5)));
    for (name, button) in [("nunchuk", B::Z), ("classic", B::ClassicZr)] {
        let w = profile(0);
        let of = controls(w.sys.wii.config.get("standard").unwrap());
        let at = of.iter().position(|t| *t == Trigger::press(&[button]));
        let w = w.ok_on(WiiRow::Control(at.unwrap()));
        show(&format!("control-{name}"), w);
    }
    show("groups", profile(0).ok_on(WiiRow::Assign));
    show(
        "groups-of-a-control",
        profile(0)
            .ok_on(WiiRow::Control(5))
            .choose(WiiChoice::ChangeAction),
    );
    for (n, g) in Group::ALL.iter().enumerate() {
        let mut w = profile(0).ok_on(WiiRow::Assign);
        w.go(&vec![Down; n]);
        w.go(&[Ok]);
        show(
            &format!("actions-{}", g.label().to_lowercase().replace(' ', "-")),
            w,
        );
    }
    let mute = || World::connected().assign(0, Group::Media, &WiiAction::Mute);
    show("press", mute());
    // Held sideways: the D-pad's right end is up.
    let pad = WiiAction::Pad(PadButton::Rb);
    let sideways = || {
        let mut w = World::connected();
        w.remote().extension = Extension::None;
        w.assign(3, Group::Controller, &pad)
    };
    show("press-sideways", sideways().button(&[B::Right], true));
    show("confirm-sideways", sideways().tap(&[B::Right]));
    show("press-two", mute().button(&[B::One, B::Two], true));
    show(
        "press-too-many",
        mute().button(&[B::One, B::Two, B::A, B::Up], true),
    );
    let mut w = mute();
    w.status().remotes.clear();
    show("press-no-remote", w);
    show("confirm-free", mute().tap(&[B::One, B::Two]));
    show("confirm-taken", mute().tap(&[B::A]));
    let mut w = mute().tap(&[B::ClassicX]).choose(WiiChoice::When);
    w.go(&[Down, Down]);
    show("confirm-held", w);
    show(
        "confirm-twice",
        World::connected()
            .assign(0, Group::Media, &WiiAction::PlayPause)
            .tap(&[B::One, B::A]),
    );
    show(
        "confirm-no-way-home",
        World::connected()
            .assign(0, Group::Keyboard, &WiiAction::Key(57))
            .tap(&[B::Home]),
    );
    show("ask-reset-profile", {
        let w = mute().tap(&[B::One, B::Two]).choose(WiiChoice::Save);
        w.ok_on(WiiRow::Reset)
    });
    show("ask-delete-profile", {
        let mut w = World::connected();
        let config = &mut w.sys.wii.config;
        let id = config.duplicate("standard", "Couch").unwrap();
        let n = config.profiles.iter().position(|p| p.id == id).unwrap();
        let w = w.open().ok_on(WiiRow::Buttons).ok_on(WiiRow::Profile(n));
        w.ok_on(WiiRow::Delete)
    });
}

#[test]
fn a_level_remote_is_not_turned_by_minus_nothing() {
    for (roll, text) in [(-0.4, "0°"), (0.4, "0°"), (-12.6, "-13°"), (180.0, "180°")] {
        assert_eq!(super::turned(roll), text);
    }
}

/// Texts that only show up in states without a scene of their own.
fn other_texts() {
    let actions = Group::ALL.iter().flat_map(|g| g.actions());
    let actions = actions.map(|a| a.label().0.to_owned());
    let enums = [
        Button::ALL.map(Button::label).to_vec(),
        StickUse::ALL.map(StickUse::label).to_vec(),
        SEARCHABLE.map(|(_, title)| title).to_vec(),
        vec![
            Kind::Remote.label(),
            Kind::ProController.label(),
            Kind::BalanceBoard.label(),
            Extension::Classic.label(),
            Extension::Other.label(),
            Infrared::Unused.label(),
            Infrared::Failed.label(),
        ],
        // Notes and toasts.
        vec![
            "Battery empty",
            "Not available in this session",
            "Your own",
            "Turn Bluetooth on first",
            "Holding Home still opens Home",
            "Type a name",
            "Too many profiles of your own. Delete one first.",
            "Use buttons of one controller",
            "That didn't fit. Once more, from the first target.",
            "Forget and reset the buttons",
            "Name of the profile",
            "No Bluetooth adapter",
            "Driver missing",
            "No pointer",
            "No keys for apps",
            "%1 connected",
            "Open %1",
            "Could not save: %1",
        ],
    ];
    for text in actions.chain(enums.concat().into_iter().map(str::to_owned)) {
        crate::i18n::tr(&text);
    }
}

/// Draw a part of them in `locale`: every `of`th, from `part` on. What is
/// wrong with the layout comes back, and the texts without a translation.
fn draw_part(locale: &'static str, part: usize, of: usize) -> (Vec<String>, BTreeSet<String>) {
    let mut wrong = Vec::new();
    let missing = trial::speak(locale, || {
        let mut stage = Stage::new();
        let mut n = 0;
        scenes(|name, w| {
            n += 1;
            if n % of != part {
                return;
            }
            // The whole screen, as on the TV.
            let hits = stage.play(0.5, |c, now| w.view(now, |v| screen::draw(c, v)));
            stage.picture(&format!("{locale}-{name}"));
            let Some(Overlay::Wii(d)) = w.shell.overlay() else {
                let focus = Target::SettingsRow(w.shell.settings_row);
                if !hits.iter().any(|(_, t)| *t == focus) {
                    wrong.push(format!("{locale}, {name}: the focused row is out of sight"));
                }
                return;
            };
            // The dialog alone, so that nothing shines through.
            let hits = stage.play(0.3, |c, now| w.view(now, |v| super::draw(c, v, d)));
            let faults = stage.faults(&hits, d.choices(&w.ctx()).len());
            wrong.extend(faults.into_iter().map(|f| format!("{locale}, {name}: {f}")));
        });
    });
    (wrong, missing)
}

/// Rumble and lights can be seen on the screen too, for as long as they last.
#[test]
fn the_picture_does_what_the_remote_is_asked_to() {
    let mut stage = Stage::new();
    let look = |stage: &mut Stage, w: &World, secs: f64| {
        let r = &w.sys.wii.status.as_ref().unwrap().remotes[0];
        let mut seen = Vec::new();
        stage.play::<Target>(secs, |c, now| {
            seen.push(w.view(now, |v| super::answers(c, v, r)));
        });
        seen
    };
    let rests = vec![(0.0, 1); 3];
    let mut w = World::connected().open().ok_on(WiiRow::Test);
    assert_eq!(look(&mut stage, &w, 1.0), rests);

    w = w.choose(WiiChoice::Rumble);
    let shakes = look(&mut stage, &w, 0.2);
    assert!(
        shakes[1..]
            .iter()
            .all(|(off, light)| off.abs() > 0.1 && *light == 1)
    );
    look(&mut stage, &w, 0.4);
    assert_eq!(look(&mut stage, &w, 1.0), rests);

    // The lights run there and back again, in step with the remote's.
    w = w.choose(WiiChoice::Lights);
    let step = LIGHTS_STEP.as_secs_f64();
    look(&mut stage, &w, step * 0.03);
    let run: Vec<_> = (0..3)
        .flat_map(|_| look(&mut stage, &w, step * 3.0))
        .collect();
    let run: Vec<_> = run.into_iter().map(|(_, light)| light).collect();
    assert_eq!(run[..6], LIGHTS_RUN[1..]);
    assert_eq!(run[6..], [1, 1, 1], "the player's own light again");

    // One that can do neither does not pretend to.
    w.remote().rumble = false;
    w.remote().lights = false;
    let w = w.choose(WiiChoice::Rumble).choose(WiiChoice::Lights);
    assert_eq!(look(&mut stage, &w, 0.1), rests);
}

/// A click on the bar of a slider brings it to that place.
#[test]
fn a_slider_is_set_where_it_is_clicked() {
    let mut stage = Stage::new();
    let mut w = World::connected().open().ok_on(WiiRow::Pointer);
    let k = w.at(WiiRow::Speed);
    let (left, length) = widgets::slider_track(368.0, 836.0);
    let mut place = |w: &World, share: f32| {
        let y = 120.0 + 70.0 * k as f32 + 30.0;
        let mut at = eframe::egui::Pos2::ZERO;
        let hits = stage.play(0.5, |c, now| {
            at = c.r(left + length * share, y, 0.0, 0.0).min;
            w.view(now, |v| screen::draw(c, v));
        });
        screen::hit_test(&hits, at)
    };
    // A little beside its ends counts as well.
    for (share, percent) in [
        (-0.08, 0),
        (0.0, 0),
        (0.24, 25),
        (0.5, 50),
        (0.98, 100),
        (1.08, 100),
    ] {
        let want = Target::SettingsLevel(k, percent);
        assert_eq!(place(&w, share), Some(want), "{share}");
    }
    let row = Some(Target::SettingsRow(k));
    for beside in [-0.2, 1.2] {
        assert_eq!(place(&w, beside), row, "{beside}");
    }
    // Nor does one do anything that can't be set now.
    w.sys.wii.config.pointer.enabled = false;
    assert_eq!(place(&w, 0.5), row);
}

#[test]
fn a_slider_that_is_pulled_goes_to_its_end_and_no_further() {
    use eframe::egui::{Rect, pos2, vec2};
    let at = |x: f32, t| (Rect::from_min_size(pos2(x, 10.0), vec2(10.0, 40.0)), t);
    let hits = [
        at(0.0, Target::SettingsRow(2)),
        at(100.0, Target::SettingsLevel(2, 0)),
        at(110.0, Target::SettingsLevel(2, 50)),
        at(120.0, Target::SettingsLevel(2, 100)),
        at(130.0, Target::SettingsLevel(3, 0)),
    ];
    for (x, percent) in [(-50.0, 0), (112.0, 50), (700.0, 100)] {
        let pulled = screen::level_at(&hits, Target::SettingsLevel(2, 50), x);
        assert_eq!(pulled, Some(Target::SettingsLevel(2, percent)), "{x}");
    }
    assert_eq!(
        screen::level_at(&hits, Target::QuickLevel(2, 50), 0.0),
        None
    );
}

/// One on a colour takes that colour.
#[test]
fn a_colour_is_taken_where_it_is_clicked() {
    let mut stage = Stage::new();
    let mut w = World::connected();
    w.shell.page = Page::Settings;
    let page = |c: &Category| *c == Category::Customization;
    w.shell.settings_cat = Category::ALL.iter().position(page).unwrap();
    let rows = w.shell.settings_rows(&w.ctx());
    let k = rows.iter().position(|r| r.id == RowId::Accent).unwrap();
    let mut place = |x: f32| {
        let mut at = eframe::egui::Pos2::ZERO;
        let hits = stage.play(0.5, |c, now| {
            at = c.r(x, 120.0 + 70.0 * k as f32 + 30.0, 0.0, 0.0).min;
            w.view(now, |v| screen::draw(c, v));
        });
        screen::hit_test(&hits, at)
    };
    for i in 0..ACCENTS.len() {
        // The dot is 24 wide; a little beside it counts as well.
        for beside in [-14.0, 0.0, 14.0] {
            let x = screen::colour_x(i) + beside;
            assert_eq!(place(x), Some(Target::SettingsColour(k, i)), "{x}");
        }
    }
    for x in [380.0, 860.0, 1200.0] {
        assert_eq!(place(x), Some(Target::SettingsRow(k)), "{x}");
    }
}

/// So does one on the volume in Quick settings, whose speaker mutes.
#[test]
fn the_volume_in_quick_settings_is_set_where_it_is_clicked() {
    let mut stage = Stage::new();
    let mut w = World::connected();
    w.sys.volume = Some(VolumeState {
        percent: 40,
        muted: false,
    });
    w.shell.quick_app = Some(QuickApp {
        name: "Firefox".into(),
        mouse: Some(true),
        keyboard: true,
        larger: Some(true),
        game: false,
    });
    // The buttons of an app push the bar down.
    for (over_app, y) in [(false, 516.0), (true, 612.0)] {
        w.shell.open_quick(over_app);
        let row = w.shell.quick_offset() + QUICK_ITEMS.len();
        let mut place = |w: &World, x: f32| {
            let mut at = eframe::egui::Pos2::ZERO;
            let hits = stage.play(0.5, |c, now| {
                at = c.r(x, y, 0.0, 0.0).min;
                w.view(now, |v| screen::draw(c, v));
            });
            screen::hit_test(&hits, at)
        };
        let (left, length) = screen::QUICK_VOLUME;
        for (share, percent) in [
            (-0.03, 0),
            (0.0, 0),
            (0.24, 25),
            (0.5, 50),
            (0.98, 100),
            (1.03, 100),
        ] {
            let want = Target::QuickLevel(row, percent);
            let x = left + length * share;
            assert_eq!(place(&w, x), Some(want), "{share}, {over_app}");
        }
        // The speaker with some room around it, and the number.
        for x in [872.0, 896.0, 908.0, 1175.0, 1200.0, 1224.0] {
            assert_eq!(place(&w, x), Some(Target::Item(row)), "{x}, {over_app}");
        }
    }
}

/// The volume panel is pressed where it shows something; the page beside it
/// stays there for whoever points at that.
#[test]
fn the_volume_panel_can_be_pressed() {
    use catostv_core::volume_panel::{PanelPart as Part, VolumePanel};
    let mut stage = Stage::new();
    let mut w = World::connected();
    w.sys.volume = Some(VolumeState {
        percent: 40,
        muted: false,
    });
    w.sys.sinks = ["TV", "Speakers"]
        .into_iter()
        .map(|name| catostv_core::audio::Sink {
            id: 40,
            name: name.into(),
            node_name: None,
            is_default: name == "TV",
            kind: catostv_core::audio::SinkKind::Other,
            through: None,
        })
        .collect();
    let mut place = |w: &World, over_app: bool, x: f32, y: f32| {
        let mut at = eframe::egui::Pos2::ZERO;
        let hits = stage.play(0.6, |c, now| {
            at = c.r(x, y, 0.0, 0.0).min;
            view_over(over_app, &w.shell, &w.ctx(), now, |v| screen::draw(c, v));
        });
        screen::hit_test(&hits, at)
    };
    for over_app in [false, true] {
        w.shell.volume = Some(VolumePanel::default());
        for (x, y, part) in [
            (1220.0, 256.0, Part::Mute),
            (1220.0, 290.0, Part::Level(100)),
            (1200.0, 370.0, Part::Level(50)),
            (1220.0, 449.0, Part::Level(0)),
            (1220.0, 485.0, Part::Rest),
            (1150.0, 475.0, Part::Outputs),
        ] {
            let want = Some(Target::Volume(part));
            assert_eq!(place(&w, over_app, x, y), want, "{x} {y} {over_app}");
        }
        let beside = place(&w, over_app, 200.0, 450.0);
        assert_eq!(beside == Some(Target::Outside), over_app, "{beside:?}");
        assert!(!matches!(beside, Some(Target::Volume(_))), "{beside:?}");
        // The list of outputs takes the place of the name.
        w.shell.volume = Some(VolumePanel { outputs: Some(0) });
        for (y, part) in [
            (345.0, Part::Rest),
            (404.0, Part::Output(0)),
            (460.0, Part::Output(1)),
        ] {
            let want = Some(Target::Volume(part));
            assert_eq!(place(&w, over_app, 1000.0, y), want, "{y} {over_app}");
        }
    }
}

#[test]
fn every_dialog_fits_and_speaks_every_language() {
    const PARTS: usize = 4;
    let mut wrong = Vec::new();
    let mut missing = BTreeSet::new();
    std::thread::scope(|s| {
        let parts: Vec<_> = ["en", "zh-CN"]
            .into_iter()
            .flat_map(|locale| (0..PARTS).map(move |k| (locale, k)))
            .map(|(locale, k)| s.spawn(move || draw_part(locale, k, PARTS)))
            .collect();
        for part in parts {
            let (layout, texts) = part.join().unwrap();
            wrong.extend(layout);
            missing.extend(texts);
        }
    });
    missing.extend(trial::speak("zh-CN", other_texts));
    // What is printed on buttons and keys reads the same everywhere.
    let printed = |t: &str| {
        let sign = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || "+-".contains(c);
        t.len() <= 3 && t.chars().all(sign)
    };
    missing.retain(|t| !printed(t));
    wrong.extend(missing.iter().map(|t| format!("no translation: {t:?}")));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
