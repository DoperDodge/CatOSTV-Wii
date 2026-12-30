//! Settings → Bluetooth → Wii Remote.

use super::*;
use crate::bluetooth::DeviceInfo;
use crate::shell::wii::*;
use crate::wiimote::action::{Action as WiiAction, Group};
use crate::wiimote::bindings::Trigger;
use crate::wiimote::button::{Button, ButtonSet};
use crate::wiimote::config::{Bar, Bounds, Config, HandLook};
use crate::wiimote::device::{Extension, Kind};
use crate::wiimote::pairing::{PairError, PairEvent};
use crate::wiimote::pointer::{Aim, targets};
use crate::wiimote::profile::{Builtin, Hand, StickUse};
use crate::wiimote::status::{CameraState, Remote, Status};

const MAC: &str = "00:1F:32:AA:BB:CC";

/// A fixture with Bluetooth on and the service running.
fn fixture() -> Fixture {
    let mut f = Fixture::new();
    f.sys.appliance = true;
    f.sys.bluetooth.powered = true;
    f.sys.wii.status = Some(Status {
        pid: 1,
        driver: true,
        pointer: true,
        keys: true,
        remotes: vec![],
    });
    f
}

fn remote() -> Remote {
    Remote {
        address: MAC.to_lowercase(),
        kind: Kind::RemotePlus,
        battery: Some(3),
        extension: Extension::Nunchuk,
        camera: CameraState::On,
        owner: true,
        ..Remote::default()
    }
}

/// BlueZ knows the remote.
fn paired(f: &mut Fixture, connected: bool) {
    f.sys.bt_devices = vec![Device {
        address: MAC.into(),
        name: "Nintendo RVL-CNT-01-TR".into(),
    }];
    f.sys.bt_details = vec![DeviceInfo {
        address: MAC.into(),
        name: "Nintendo RVL-CNT-01-TR".into(),
        paired: true,
        connected,
        ..DeviceInfo::default()
    }];
}

/// … and it is connected, with its driver up.
fn connected() -> Fixture {
    let mut f = fixture();
    paired(&mut f, true);
    status(&mut f).remotes.push(remote());
    f
}

fn status(f: &mut Fixture) -> &mut Status {
    f.sys.wii.status.as_mut().unwrap()
}

/// Do what the GUI does with new settings, and hand back the other effects.
fn apply(f: &mut Fixture, effects: Vec<Effect>) -> Vec<Effect> {
    let mut rest = Vec::new();
    for e in effects {
        match e {
            Effect::Wii(WiiEffect::Save(c)) => {
                // What is saved is what is read again.
                assert_eq!(Config::parse(&c.to_text()), *c);
                f.sys.wii.config = *c;
            }
            e => rest.push(e),
        }
    }
    rest
}

/// Press keys and keep the settings that come out of it.
fn go(s: &mut Shell, f: &mut Fixture, actions: &[Action]) -> Vec<Effect> {
    let mut rest = Vec::new();
    for a in actions {
        let effects = s.handle(*a, &f.ctx());
        rest.extend(apply(f, effects));
    }
    // The next frame.
    s.clamp(&f.ctx());
    rest
}

/// Focus a row and press OK.
fn ok_on(s: &mut Shell, f: &mut Fixture, id: WiiRow) -> Vec<Effect> {
    let rows = s.settings_rows(&f.ctx());
    s.settings_row = rows
        .iter()
        .position(|r| r.id == RowId::Wii(id))
        .unwrap_or_else(|| panic!("no {id:?} in {rows:#?}"));
    s.clamp(&f.ctx());
    go(s, f, &[Ok])
}

/// Choose a button of the open dialog.
fn choose(s: &mut Shell, f: &mut Fixture, choice: WiiChoice) -> Vec<Effect> {
    let at = dialog(s)
        .choices(&f.ctx())
        .iter()
        .position(|c| *c == choice)
        .unwrap_or_else(|| panic!("no {choice:?} in {:?}", dialog(s)));
    for _ in 0..8 {
        s.handle(Up, &f.ctx());
    }
    for _ in 0..at {
        s.handle(Down, &f.ctx());
    }
    go(s, f, &[Ok])
}

fn dialog(s: &Shell) -> &WiiDialog {
    match s.overlay() {
        Some(Overlay::Wii(d)) => d,
        o => panic!("no dialog of these pages: {o:?}"),
    }
}

fn step(s: &Shell) -> &WiiPairStep {
    match dialog(s) {
        WiiDialog::Pair { step, .. } => step,
        d => panic!("{d:?}"),
    }
}

fn open(f: &mut Fixture) -> Shell {
    let mut s = Shell::new();
    open_settings(&mut s, f, Category::Bluetooth);
    assert!(ok_on(&mut s, f, WiiRow::Open).is_empty());
    assert_eq!(s.wii_page(), Some(&WiiPage::Main));
    s
}

fn row(s: &Shell, f: &Fixture, id: WiiRow) -> crate::settings::Row {
    s.settings_rows(&f.ctx())
        .into_iter()
        .find(|r| r.id == RowId::Wii(id))
        .unwrap_or_else(|| panic!("no {id:?}"))
}

fn has(s: &Shell, f: &Fixture, id: WiiRow) -> bool {
    let rows = s.settings_rows(&f.ctx());
    rows.iter().any(|r| r.id == RowId::Wii(id))
}

fn at(s: &Shell, f: &Fixture, id: WiiRow) -> usize {
    let rows = s.settings_rows(&f.ctx());
    rows.iter().position(|r| r.id == RowId::Wii(id)).unwrap()
}

/// The remote's buttons, one after the other.
fn tap(s: &mut Shell, f: &mut Fixture, buttons: &[Button]) -> Vec<Effect> {
    let mut rest = Vec::new();
    for pressed in [true, false] {
        for b in buttons {
            let effects = s.on_wii_button(*b, pressed, &f.ctx());
            rest.extend(apply(f, effects));
        }
    }
    rest
}

fn text(t: Trigger) -> String {
    trigger_text(t, &english)
}

fn does(f: &Fixture, profile: &str, t: Trigger) -> Option<WiiAction> {
    let p = f.sys.wii.config.get(profile).unwrap();
    p.action_of(t).cloned()
}

#[test]
fn several_controls_in_one_line_tell_the_controllers_apart() {
    let all = [
        Trigger::press(&[Button::Plus]),
        Trigger::hold(&[Button::ClassicPlus]),
        Trigger::press(&[Button::Z, Button::C]),
    ];
    assert_eq!(triggers_text(&all, &english), "+, Hold Classic +, C + Z");
}

// ------------------------------------------------------------------ pages

#[test]
fn the_pages_open_under_bluetooth_and_back_leads_out() {
    let mut f = connected();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Bluetooth);
    let rows = s.settings_rows(&f.ctx());
    let last = rows.last().unwrap();
    assert_eq!(last.id, RowId::Wii(WiiRow::Open), "under the devices");
    assert_eq!((&*last.title, &*last.value), ("Wii Remote", "Connected"));
    // The remote is not in the list of other devices as well.
    assert!(!rows.iter().any(|r| matches!(r.id, RowId::BtDevice(_))));

    let at = rows.len() - 1;
    ok_on(&mut s, &mut f, WiiRow::Open);
    assert_eq!(s.settings_row, 0);
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    let list = s.settings_row;
    ok_on(&mut s, &mut f, WiiRow::Profile(2));
    assert_eq!(
        s.wii_title(&f.ctx(), &english).as_deref(),
        Some("Pointer and mouse")
    );
    // Back, step by step, each time to the row that led here.
    go(&mut s, &mut f, &[Back]);
    assert_eq!(s.wii_page(), Some(&WiiPage::Buttons));
    assert_ne!(s.settings_row, list);
    assert_eq!(
        s.settings_rows(&f.ctx())[s.settings_row].id,
        RowId::Wii(WiiRow::Profile(2))
    );
    go(&mut s, &mut f, &[Left]);
    assert_eq!(s.wii_page(), Some(&WiiPage::Main));
    go(&mut s, &mut f, &[Back]);
    assert_eq!((s.wii_page(), s.settings_row), (None, at));
    assert!(s.settings_rows_focus);
    go(&mut s, &mut f, &[Back]);
    assert!(!s.settings_rows_focus);
}

#[test]
fn the_hand_may_pass_over_the_categories() {
    let mut f = connected();
    let mut s = open(&mut f);
    s.pointer(Target::SettingsCat(0), false, &f.ctx());
    assert_eq!(s.wii_page(), Some(&WiiPage::Main));
    assert_eq!(s.current_category(), Category::Bluetooth);
    // A click is meant.
    s.pointer(Target::SettingsCat(0), true, &f.ctx());
    s.clamp(&f.ctx());
    assert_eq!(s.wii_page(), None);
    assert_eq!(s.settings_cat, 0);

    // Home, and Settings opened again, start over.
    let mut s = open(&mut f);
    s.handle(Home, &f.ctx());
    s.handle_ipc(ShellCommand::Settings);
    assert_eq!(s.wii_page(), None);
}

#[test]
fn a_page_has_a_button_that_leads_back() {
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Pointer);
    // Passing over it does nothing.
    s.pointer(Target::Outside, false, &f.ctx());
    assert_eq!(s.wii_page(), Some(&WiiPage::Pointer));
    s.pointer(Target::Outside, true, &f.ctx());
    assert_eq!(s.wii_page(), Some(&WiiPage::Main));
    s.pointer(Target::Outside, true, &f.ctx());
    assert_eq!(s.wii_page(), None);
    // The category itself has none: nothing to click there.
    s.pointer(Target::Outside, true, &f.ctx());
    assert_eq!(s.page, Page::Settings);
    // Beside a dialog it closes that, not the page.
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Help);
    s.pointer(Target::Outside, true, &f.ctx());
    assert!(s.overlay().is_none());
    assert_eq!(s.wii_page(), Some(&WiiPage::Main));
}

#[test]
fn navigation_and_controllers_leads_to_the_same_pages() {
    let mut f = fixture();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Keys);
    assert!(!has(&s, &f, WiiRow::Open), "nothing to show yet");
    paired(&mut f, false);
    let rows = s.settings_rows(&f.ctx());
    assert!(has(&s, &f, WiiRow::Open));
    assert!(!rows.iter().any(|r| matches!(r.id, RowId::BtDevice(_))));
    ok_on(&mut s, &mut f, WiiRow::Open);
    assert_eq!(s.wii_page(), Some(&WiiPage::Main));
    go(&mut s, &mut f, &[Back]);
    assert_eq!(s.current_category(), Category::Keys);
    assert_eq!(
        s.settings_rows(&f.ctx())[s.settings_row].id,
        RowId::Wii(WiiRow::Open)
    );
}

#[test]
fn the_page_says_what_is_known_and_no_more() {
    // Nothing connected: no invented state, and nothing to test.
    let mut f = fixture();
    let s = open(&mut f);
    assert!(!has(&s, &f, WiiRow::Infrared));
    assert!(!has(&s, &f, WiiRow::Problem));
    assert!(!has(&s, &f, WiiRow::Remote(0)));
    assert!(row(&s, &f, WiiRow::Test).disabled);
    // No service, no driver.
    status(&mut f).driver = false;
    assert_eq!(row(&s, &f, WiiRow::Problem).value, "Missing");
    f.sys.wii.status = None;
    assert_eq!(row(&s, &f, WiiRow::Problem).value, "Not running");

    // Paired, asleep.
    let mut f = fixture();
    paired(&mut f, false);
    let r = row(&s, &f, WiiRow::Remote(0));
    assert_eq!(
        (&*r.title, &*r.subtitle, &*r.value),
        ("Wii Remote Plus", "", "Not connected")
    );
    f.sys.bt_details[0].paired = false;
    assert_eq!(row(&s, &f, WiiRow::Remote(0)).value, "Pair again");

    // Connected.
    let mut f = connected();
    let r = row(&s, &f, WiiRow::Remote(0));
    assert_eq!(r.subtitle, "Player 1 · Battery 3 of 4 · Nunchuk");
    assert_eq!(r.value, "Connected");
    status(&mut f).remotes[0].battery = None;
    status(&mut f).remotes[0].extension = Extension::None;
    assert_eq!(
        row(&s, &f, WiiRow::Remote(0)).subtitle,
        "Player 1 · Battery not reported"
    );
    // It has only just connected: not a word about it until it was asked.
    status(&mut f).remotes[0].battery_awaited = true;
    assert_eq!(row(&s, &f, WiiRow::Remote(0)).subtitle, "Player 1");
    // BlueZ's list is a few seconds behind: it is there all the same, once.
    f.sys.bt_devices.clear();
    f.sys.bt_details.clear();
    assert_eq!(row(&s, &f, WiiRow::Remote(0)).value, "Connected");
    assert!(!has(&s, &f, WiiRow::Remote(1)));
}

#[test]
fn infrared_is_reported_as_light_never_as_a_bar() {
    let mut f = connected();
    let s = open(&mut f);
    let missing = row(&s, &f, WiiRow::Infrared);
    assert_eq!(missing.value, "No IR signal detected");
    assert!(missing.subtitle.starts_with("IR tracking not detected"));
    status(&mut f).remotes[0].dots = vec![(300, 400), (700, 400)];
    let seen = row(&s, &f, WiiRow::Infrared);
    assert_eq!((&*seen.value, &*seen.subtitle), ("IR signal detected", ""));
    status(&mut f).remotes[0].dots.clear();
    status(&mut f).remotes[0].camera = CameraState::Off;
    assert_eq!(row(&s, &f, WiiRow::Infrared).value, "Off");
    status(&mut f).remotes[0].camera = CameraState::Failed;
    assert_eq!(row(&s, &f, WiiRow::Infrared).value, "Didn't start");
    // OK explains it.
    let mut s = s;
    ok_on(&mut s, &mut f, WiiRow::Infrared);
    let WiiDialog::Help { index } = dialog(&s) else {
        panic!()
    };
    assert_eq!(WII_HELP[*index].0, "No IR signal detected");
    for (_, text) in WII_HELP {
        assert!(!text.contains("bar connected"), "{text}");
    }
}

// ------------------------------------------------------------- connecting

#[test]
fn connecting_a_new_remote() {
    let mut f = fixture();
    let mut s = open(&mut f);
    f.sys.bluetooth.powered = false;
    let off = go(&mut s, &mut f, &[Ok]);
    assert!(matches!(&off[..], [Effect::Toast(t)] if t.contains("on first")));

    f.sys.bluetooth.powered = true;
    assert_eq!(
        go(&mut s, &mut f, &[Ok]),
        [Effect::Wii(WiiEffect::Pair)],
        "only after an explicit OK"
    );
    assert!(s.wii_pairing());
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Live);
    s.on_wii_pair(PairEvent::Found);
    assert!(s.wii_pairing(), "the helper is still at work");
    s.on_wii_pair(PairEvent::Connected(MAC.into()));
    assert!(!s.wii_pairing());
    // Its driver needs a moment.
    s.on_wii_status(100.0, &f.sys);
    s.on_wii_status(101.0, &f.sys);
    assert!(matches!(
        dialog(&s),
        WiiDialog::Pair {
            step: WiiPairStep::Starting { .. },
            ..
        }
    ));
    status(&mut f).remotes.push(remote());
    s.on_wii_status(102.0, &f.sys);
    assert!(matches!(
        dialog(&s),
        WiiDialog::Pair {
            step: WiiPairStep::Done { .. },
            ..
        }
    ));
    choose(&mut s, &mut f, WiiChoice::Calibrate);
    assert!(matches!(dialog(&s), WiiDialog::Calibrate(_)));
    go(&mut s, &mut f, &[Back]);
    assert!(s.overlay().is_none());
}

#[test]
fn failed_attempts_say_why_and_can_be_repeated() {
    let mut f = fixture();
    let mut s = open(&mut f);
    go(&mut s, &mut f, &[Ok]);
    s.on_wii_pair(PairEvent::Failed(PairError::NotFound));
    assert!(!s.wii_pairing());
    choose(&mut s, &mut f, WiiChoice::Help);
    assert!(matches!(dialog(&s), WiiDialog::Help { index: 0 }));
    go(&mut s, &mut f, &[Back]);
    assert_eq!(
        choose(&mut s, &mut f, WiiChoice::Again),
        [Effect::Wii(WiiEffect::Pair)]
    );
    assert!(s.wii_pairing());
    // Closing the dialog ends the search; a late answer changes nothing.
    go(&mut s, &mut f, &[Back]);
    assert!(!s.wii_pairing() && s.overlay().is_none());
    s.on_wii_pair(PairEvent::Found);
    assert!(s.overlay().is_none());

    // Connected, but no driver ever makes a device of it.
    go(&mut s, &mut f, &[Ok]);
    s.on_wii_pair(PairEvent::Connected(MAC.into()));
    s.on_wii_status(10.0, &f.sys);
    s.on_wii_status(17.0, &f.sys);
    assert!(!matches!(
        dialog(&s),
        WiiDialog::Pair {
            step: WiiPairStep::Failed(_),
            ..
        }
    ));
    s.on_wii_status(18.5, &f.sys);
    assert!(matches!(
        dialog(&s),
        WiiDialog::Pair {
            step: WiiPairStep::Failed(PairError::NoDriver),
            ..
        }
    ));
    go(&mut s, &mut f, &[Back]);

    // No adapter: nothing to wait for.
    f.sys.bluetooth.available = false;
    assert!(ok_on(&mut s, &mut f, WiiRow::Pair).is_empty());
    assert!(matches!(
        dialog(&s),
        WiiDialog::Pair {
            step: WiiPairStep::Failed(PairError::NoAdapter),
            ..
        }
    ));
}

#[test]
fn a_known_remote_that_comes_back_by_itself_ends_the_search() {
    let mut f = connected();
    let mut s = open(&mut f);
    go(&mut s, &mut f, &[Ok]);
    // The one that is here already is not the one that is looked for.
    s.on_wii_status(1.0, &f.sys);
    assert_eq!(*step(&s), WiiPairStep::Searching);
    status(&mut f).remotes.push(Remote {
        id: 2,
        address: "00:1f:32:00:00:02".into(),
        ..remote()
    });
    // The helper has found something: it says when that is done.
    let mut found = s.clone();
    found.on_wii_pair(PairEvent::Found);
    found.on_wii_status(2.0, &f.sys);
    assert_eq!(*step(&found), WiiPairStep::Connecting);
    s.on_wii_status(2.0, &f.sys);
    assert_eq!(
        *step(&s),
        WiiPairStep::Done {
            address: "00:1f:32:00:00:02".into()
        }
    );
    assert!(!s.wii_pairing());
}

#[test]
fn the_other_bluetooth_lists_lead_here() {
    let mut f = fixture();
    paired(&mut f, false);
    // Control Center → Bluetooth: the switch, then the remote.
    let mut s = Shell::new();
    s.overlays.push(Overlay::QuickBluetooth { index: 0 });
    assert!(go(&mut s, &mut f, &[Down, Ok]).is_empty());
    assert!(matches!(step(&s), WiiPairStep::Waking { .. }));
    assert!(s.bt_busy.is_none());
    go(&mut s, &mut f, &[Back]);
    // Without its pairing: with SYNC.
    f.sys.bt_details[0].paired = false;
    assert_eq!(go(&mut s, &mut f, &[Ok]), [Effect::Wii(WiiEffect::Pair)]);
    go(&mut s, &mut f, &[Back]);
    // Connected: switched off, like every other device.
    paired(&mut f, true);
    assert_eq!(
        go(&mut s, &mut f, &[Ok]),
        [Effect::BtDisconnect(MAC.into())]
    );

    // "Pair a new device" found one.
    let mut s = Shell::new();
    s.overlays.push(Overlay::BtScan { index: 0 });
    s.bt_scan = Scan::Done(vec![Device {
        address: MAC.into(),
        name: "Nintendo RVL-CNT-01".into(),
    }]);
    assert_eq!(go(&mut s, &mut f, &[Ok]), [Effect::Wii(WiiEffect::Pair)]);
    assert!(s.wii_pairing() && s.overlays.len() == 1);
}

#[test]
fn search_finds_the_pages() {
    let mut f = connected();
    let find = |f: &Fixture, text: &str| {
        let mut s = Shell::new();
        s.handle_ipc(ShellCommand::Search);
        s.search_osk.set_text(text);
        s.search_focus = SearchFocus::Results;
        s.top_focus = false;
        (s.search_results(&f.ctx()), s)
    };
    let (hits, _) = find(&f, "wii");
    let titles: Vec<&str> = hits
        .iter()
        .map(|h| match h {
            SearchHit::Setting { title, .. } => title.as_str(),
            h => panic!("{h:?}"),
        })
        .collect();
    assert_eq!(titles[0], "Wii Remote");
    assert_eq!(titles.iter().filter(|t| **t == "Wii Remote").count(), 1);
    // Every one of them leads to its row.
    for (id, title) in SEARCHABLE {
        let (hits, mut s) = find(&f, title);
        assert_eq!(hits.len(), 1, "{title}");
        go(&mut s, &mut f, &[Ok]);
        assert_eq!(s.page, Page::Settings);
        assert_eq!(
            s.settings_rows(&f.ctx())[s.settings_row].id,
            RowId::Wii(id),
            "{title}"
        );
        assert!(s.overlay().is_none(), "found, not started");
        go(&mut s, &mut f, &[Back]);
        assert!(s.settings_rows_focus && s.wii_page() != Some(&WiiPage::Pointer));
    }
}

#[test]
fn one_remotes_sheet() {
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Remote(0));
    assert_eq!(
        choose(&mut s, &mut f, WiiChoice::Find),
        [
            Effect::Wii(WiiEffect::Rumble(1)),
            Effect::Wii(WiiEffect::Lights(1))
        ]
    );
    assert_eq!(
        choose(&mut s, &mut f, WiiChoice::Disconnect),
        [Effect::BtDisconnect(MAC.into())]
    );
    assert!(s.overlay().is_none());

    // Asleep: only a button on the remote wakes it. That is what is asked
    // for, and nothing calls it in vain.
    status(&mut f).remotes.clear();
    f.sys.bt_details[0].connected = false;
    ok_on(&mut s, &mut f, WiiRow::Remote(0));
    assert!(choose(&mut s, &mut f, WiiChoice::Connect).is_empty());
    assert!(!s.wii_pairing(), "nothing to search for");
    s.on_wii_status(1.0, &f.sys);
    s.on_wii_status(60.0, &f.sys);
    assert!(matches!(step(&s), WiiPairStep::Waking { .. }));
    status(&mut f).remotes.push(remote());
    s.on_wii_status(61.0, &f.sys);
    assert!(matches!(step(&s), WiiPairStep::Done { .. }));
    choose(&mut s, &mut f, WiiChoice::Done);
    status(&mut f).remotes.clear();
    // It may have forgotten this TV.
    ok_on(&mut s, &mut f, WiiRow::Remote(0));
    choose(&mut s, &mut f, WiiChoice::Connect);
    assert_eq!(
        choose(&mut s, &mut f, WiiChoice::PairAgain),
        [Effect::Wii(WiiEffect::Pair)]
    );
    go(&mut s, &mut f, &[Back]);
    // Its pairing is gone: connecting cannot work.
    f.sys.bt_details[0].paired = false;
    ok_on(&mut s, &mut f, WiiRow::Remote(0));
    assert!(!dialog(&s).choices(&f.ctx()).contains(&WiiChoice::Connect));
    assert_eq!(
        choose(&mut s, &mut f, WiiChoice::PairAgain),
        [Effect::Wii(WiiEffect::Pair)]
    );
}

#[test]
fn forgetting_asks_first_and_keeps_the_buttons_unless_told() {
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Remote(0));
    choose(&mut s, &mut f, WiiChoice::Forget);
    // Cancel has the focus; nothing of the user's is at stake here.
    assert_eq!(
        dialog(&s).choices(&f.ctx()),
        [WiiChoice::Cancel, WiiChoice::Forget]
    );
    assert!(go(&mut s, &mut f, &[Ok]).is_empty());
    assert!(matches!(dialog(&s), WiiDialog::Remote { .. }));
    choose(&mut s, &mut f, WiiChoice::Forget);
    assert_eq!(
        choose(&mut s, &mut f, WiiChoice::Forget),
        [Effect::BtForget(MAC.into())]
    );
    assert!(s.overlay().is_none());

    // With buttons of one's own there are two ways to say yes.
    f.sys.wii.config.duplicate("standard", "Mine").unwrap();
    f.sys.wii.config.profile = "user-1".into();
    let mine = f.sys.wii.config.clone();
    for (choice, kept) in [(WiiChoice::Forget, true), (WiiChoice::ForgetAll, false)] {
        ok_on(&mut s, &mut f, WiiRow::Remote(0));
        choose(&mut s, &mut f, WiiChoice::Forget);
        assert_eq!(
            choose(&mut s, &mut f, choice),
            [Effect::BtForget(MAC.into())]
        );
        assert_eq!(f.sys.wii.config == mine, kept, "{choice:?}");
    }
    assert_eq!(f.sys.wii.config, Config::default());
}

// ---------------------------------------------------------------- pointer

#[test]
fn pointer_settings() {
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Pointer);
    assert!(row(&s, &f, WiiRow::ResetPointer).disabled);

    // OK, then Left and Right.
    ok_on(&mut s, &mut f, WiiRow::Speed);
    go(&mut s, &mut f, &[Right, Right, Left]);
    assert_eq!(f.sys.wii.config.pointer.sensitivity, 55);
    go(&mut s, &mut f, &[Left; 30]);
    assert_eq!(f.sys.wii.config.pointer.sensitivity, 0);
    go(&mut s, &mut f, &[Ok]);
    for id in [
        WiiRow::Smoothing,
        WiiRow::Jitter,
        WiiRow::DeadZone,
        WiiRow::Acceleration,
    ] {
        let before = row(&s, &f, id).value;
        ok_on(&mut s, &mut f, id);
        go(&mut s, &mut f, &[Right, Ok]);
        assert_ne!(row(&s, &f, id).value, before, "{id:?}");
    }
    for id in [
        WiiRow::InvertX,
        WiiRow::InvertY,
        WiiRow::Motion,
        WiiRow::Feedback,
    ] {
        let before = row(&s, &f, id).value;
        ok_on(&mut s, &mut f, id);
        assert_ne!(row(&s, &f, id).value, before, "{id:?}");
    }
    let p = &f.sys.wii.config.pointer;
    assert!(p.invert_x && p.invert_y && p.motion && !p.feedback);

    // A click on a slider sets it to that place; hovering only selects it.
    let i = at(&s, &f, WiiRow::Speed);
    assert!(can_be_set(&s.settings_rows(&f.ctx())[i]));
    let e = s.pointer(Target::SettingsLevel(i, 85), false, &f.ctx());
    assert!(e.is_empty());
    assert_eq!(s.settings_row, i);
    let e = s.pointer(Target::SettingsLevel(i, 85), true, &f.ctx());
    apply(&mut f, e);
    assert_eq!(f.sys.wii.config.pointer.sensitivity, 85);
    assert_eq!((s.settings_row, s.settings_editing), (i, None));
    let e = s.pointer(Target::SettingsLevel(i, 85), true, &f.ctx());
    assert!(e.is_empty(), "nothing to save");
    // The arrows go on from there.
    ok_on(&mut s, &mut f, WiiRow::Speed);
    go(&mut s, &mut f, &[Left, Ok]);
    assert_eq!(f.sys.wii.config.pointer.sensitivity, 80);
    for (id, get) in [
        (
            WiiRow::Smoothing,
            (|c: &Config| c.pointer.smoothing) as fn(&Config) -> u8,
        ),
        (WiiRow::Jitter, |c| c.pointer.jitter),
        (WiiRow::DeadZone, |c| c.pointer.dead_zone),
        (WiiRow::Acceleration, |c| c.pointer.acceleration),
    ] {
        for to in [0, 100, 35] {
            let e = s.pointer(Target::SettingsLevel(at(&s, &f, id), to), true, &f.ctx());
            apply(&mut f, e);
            assert_eq!(get(&f.sys.wii.config), to, "{id:?}");
        }
    }
    // Other rows have no such places.
    let i = at(&s, &f, WiiRow::InvertX);
    assert!(!can_be_set(&s.settings_rows(&f.ctx())[i]));
    let before = f.sys.wii.config.clone();
    let e = s.pointer(Target::SettingsLevel(i, 50), true, &f.ctx());
    assert!(e.is_empty());
    assert_eq!(f.sys.wii.config, before);

    // The mouse (and the hand) steps a choice on.
    let i = at(&s, &f, WiiRow::Look);
    let e = s.pointer(Target::SettingsRow(i), true, &f.ctx());
    apply(&mut f, e);
    assert_eq!(f.sys.wii.config.pointer.look, HandLook::Always);

    // Screens: automatic, then what is connected.
    f.sys.outputs = display::parse_wlr_randr(RANDR);
    assert_eq!(row(&s, &f, WiiRow::Display).value, "Automatic");
    ok_on(&mut s, &mut f, WiiRow::Display);
    go(&mut s, &mut f, &[Right]);
    assert_eq!(f.sys.wii.config.pointer.display, "HDMI-A-1");
    go(&mut s, &mut f, &[Right, Ok]);
    assert_eq!(f.sys.wii.config.pointer.display, "");

    // Everything else waits while the pointer is off.
    ok_on(&mut s, &mut f, WiiRow::Enabled);
    assert!(!f.sys.wii.config.pointer.enabled);
    assert!(row(&s, &f, WiiRow::Speed).disabled);
    assert!(!can_be_set(&row(&s, &f, WiiRow::Speed)));
    let i = at(&s, &f, WiiRow::Speed);
    let e = s.pointer(Target::SettingsLevel(i, 10), true, &f.ctx());
    assert!(e.is_empty());
    assert!(!row(&s, &f, WiiRow::Enabled).disabled);
    // Reset asks first.
    ok_on(&mut s, &mut f, WiiRow::ResetPointer);
    go(&mut s, &mut f, &[Ok]);
    assert!(!f.sys.wii.config.pointer.enabled, "Cancel has the focus");
    ok_on(&mut s, &mut f, WiiRow::ResetPointer);
    choose(&mut s, &mut f, WiiChoice::Reset);
    assert_eq!(f.sys.wii.config, Config::default());
}

/// Point at `at` for a moment, then press A.
fn aim(s: &mut Shell, f: &mut Fixture, at: (f64, f64)) -> Vec<Effect> {
    for i in 0..12 {
        // The hand trembles, and the thumb jerks the remote at the end.
        let shake = if i == 11 {
            0.3
        } else {
            f64::from(i % 3 - 1) * 0.002
        };
        status(f).remotes[0].aim = Some(Aim {
            x: at.0 + shake,
            y: at.1 - shake,
        });
        s.on_wii_status(f64::from(i) * 0.033, &f.sys);
    }
    tap(s, f, &[Button::A])
}

#[test]
fn calibration() {
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Pointer);
    ok_on(&mut s, &mut f, WiiRow::Calibrate);
    // Where is the bar? The current setting has the focus.
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Live);
    choose(&mut s, &mut f, WiiChoice::Above);
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Buttons);

    // No light, no aim.
    tap(&mut s, &mut f, &[Button::A]);
    let WiiDialog::Calibrate(c) = dialog(&s) else {
        panic!()
    };
    assert!(c.note.unwrap().contains("No IR signal"));
    assert_eq!(c.step, CalibrationStep::Aim(0));

    // A screen 0.5 wide and 0.3 high in the camera, off to the right.
    let place = |t: (f64, f64)| (0.1 + (t.0 - 0.5) * 0.5, 0.2 + (t.1 - 0.5) * 0.3);
    let at = targets(Bar::Above).map(place);
    let step = |s: &Shell| match dialog(s) {
        WiiDialog::Calibrate(c) => (c.step, c.note.is_some()),
        _ => panic!(),
    };
    assert!(aim(&mut s, &mut f, at[0]).is_empty());
    aim(&mut s, &mut f, (0.0, 0.0));
    assert_eq!(step(&s), (CalibrationStep::Aim(2), false));
    // B goes one step back, to do that one again.
    tap(&mut s, &mut f, &[Button::B]);
    assert_eq!(step(&s), (CalibrationStep::Aim(1), false));
    aim(&mut s, &mut f, at[1]);
    aim(&mut s, &mut f, at[2]);
    // Twice the same spot is no screen: start over.
    aim(&mut s, &mut f, at[2]);
    assert_eq!(step(&s), (CalibrationStep::Aim(0), true));
    assert!(f.sys.wii.config.pointer.bounds.is_none());
    for a in at {
        aim(&mut s, &mut f, a);
    }
    let p = &f.sys.wii.config.pointer;
    let found = p.bounds.unwrap();
    assert_eq!(p.bar, Bar::Above);
    let want = Bounds::upright(-0.15, 0.05, 0.35, 0.35);
    for (got, want) in found.corners.iter().zip(want.corners) {
        let off = (got.0 - want.0).hypot(got.1 - want.1);
        assert!(off < 0.01, "{found:?}");
    }
    // It is in use now; the hand is back to try it.
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Live);
    choose(&mut s, &mut f, WiiChoice::Undo);
    let p = &f.sys.wii.config.pointer;
    assert_eq!((p.bar, p.bounds), (Bar::Below, None));
    assert!(s.overlay().is_none());

    // Done keeps it, and the page says so.
    ok_on(&mut s, &mut f, WiiRow::Calibrate);
    choose(&mut s, &mut f, WiiChoice::Above);
    for a in at {
        aim(&mut s, &mut f, a);
    }
    choose(&mut s, &mut f, WiiChoice::Done);
    assert_eq!(row(&s, &f, WiiRow::Calibrate).value, "Calibrated");
    // The bar moved to the other side: measured for nothing.
    ok_on(&mut s, &mut f, WiiRow::Bar);
    go(&mut s, &mut f, &[Right, Ok]);
    assert_eq!(row(&s, &f, WiiRow::Calibrate).value, "Not calibrated");
}

// ---------------------------------------------------------------- buttons

/// From the page of a profile (or the list of profiles) to "Press …".
fn pick(s: &mut Shell, f: &mut Fixture, group: Group, action: &WiiAction) {
    for _ in 0..10 {
        s.handle(Up, &f.ctx());
    }
    let g = Group::ALL.iter().position(|x| *x == group).unwrap();
    for _ in 0..g {
        s.handle(Down, &f.ctx());
    }
    s.handle(Ok, &f.ctx());
    for _ in 0..80 {
        s.handle(Up, &f.ctx());
    }
    let actions = group_actions(group, &f.ctx());
    let a = actions.iter().position(|x| x == action).unwrap();
    for _ in 0..a {
        s.handle(Down, &f.ctx());
    }
    s.handle(Ok, &f.ctx());
}

#[test]
fn setting_up_a_button_step_by_step() {
    use Button::*;
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    // The profile in use, straight from the list.
    ok_on(&mut s, &mut f, WiiRow::Assign);
    pick(&mut s, &mut f, Group::Media, &WiiAction::Mute);
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Buttons);
    // The A that chose "Mute" is let go now: that is not the answer.
    s.on_wii_button(A, false, &f.ctx());
    assert!(matches!(dialog(&s), WiiDialog::Press { .. }));

    // Two buttons together.
    tap(&mut s, &mut f, &[One, Two]);
    let WiiDialog::Confirm { trigger, .. } = dialog(&s) else {
        panic!()
    };
    assert_eq!(text(*trigger), "1 + 2");
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Off, "buttons work again");
    assert_eq!(
        dialog(&s).choices(&f.ctx()),
        [WiiChoice::Save, WiiChoice::When, WiiChoice::Cancel]
    );
    assert!(does(&f, "standard", *trigger).is_none(), "nothing yet");
    go(&mut s, &mut f, &[Ok]);
    assert_eq!(
        does(&f, "standard", Trigger::press(&[One, Two])),
        Some(WiiAction::Mute)
    );
    assert!(s.overlay().is_none());
    assert_eq!(s.wii_page(), Some(&WiiPage::Buttons));
}

#[test]
fn held_sideways_up_is_up_in_the_dialog_too() {
    use crate::wiimote::action::PadButton;
    use Button::*;
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    ok_on(&mut s, &mut f, WiiRow::Profile(3));
    let rb = WiiAction::Pad(PadButton::Rb);
    for (extension, means) in [(Extension::None, Up), (Extension::Nunchuk, Right)] {
        status(&mut f).remotes[0].extension = extension;
        f.sys.wii.config = Config::default();
        ok_on(&mut s, &mut f, WiiRow::Assign);
        pick(&mut s, &mut f, Group::Controller, &rb);
        // The D-pad's right end, up for whoever holds it sideways.
        s.on_wii_button(Right, true, &f.ctx());
        let WiiDialog::Press { seen, .. } = dialog(&s) else {
            panic!()
        };
        assert_eq!(*seen, Right.into(), "the picture shows what is pressed");
        s.on_wii_button(Right, false, &f.ctx());
        let WiiDialog::Confirm { trigger, .. } = dialog(&s) else {
            panic!()
        };
        assert_eq!(*trigger, Trigger::press(&[means]), "{extension:?}");
        go(&mut s, &mut f, &[Ok]);
        let given: Vec<Trigger> = (f.sys.wii.config.get("game").unwrap().bindings.iter())
            .filter(|b| b.action == rb && b.trigger.buttons.len() == 1)
            .map(|b| b.trigger)
            .collect();
        assert!(given.contains(&Trigger::press(&[means])), "{given:?}");
        // … and the picture of that control lights the end to press.
        assert_eq!(pressed(means.into(), "game", &f.sys), Right.into());
        assert_eq!(meant(Right.into(), "game", &f.sys), means.into());
        // Upright profiles are not turned.
        assert_eq!(pressed(Up.into(), "standard", &f.sys), Up.into());
        assert_eq!(meant(Up.into(), "standard", &f.sys), Up.into());
    }
}

#[test]
fn conflicts_are_shown_before_anything_is_saved() {
    use Button::*;
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    ok_on(&mut s, &mut f, WiiRow::Profile(0));
    let before = f.sys.wii.config.clone();

    // B does Back; Mute would take its place.
    ok_on(&mut s, &mut f, WiiRow::Assign);
    pick(&mut s, &mut f, Group::Media, &WiiAction::Mute);
    tap(&mut s, &mut f, &[B]);
    assert_eq!(
        dialog(&s).choices(&f.ctx()),
        [WiiChoice::Replace, WiiChoice::When, WiiChoice::Cancel]
    );
    // Held instead of pressed, it is free.
    choose(&mut s, &mut f, WiiChoice::When);
    assert_eq!(
        dialog(&s).choices(&f.ctx()),
        [WiiChoice::Save, WiiChoice::When, WiiChoice::Cancel]
    );
    // … and the focus is still on that button.
    choose(&mut s, &mut f, WiiChoice::When);
    // Back: another button. Back again: another action. Nothing was saved.
    go(&mut s, &mut f, &[Back]);
    assert!(matches!(dialog(&s), WiiDialog::Press { .. }));
    go(&mut s, &mut f, &[Back, Back, Back]);
    assert!(s.overlay().is_none());
    assert_eq!(f.sys.wii.config, before);

    // Home is on Home already: move it, or keep both.
    for (choice, kept) in [(WiiChoice::KeepBoth, true), (WiiChoice::Move, false)] {
        f.sys.wii.config = before.clone();
        ok_on(&mut s, &mut f, WiiRow::Assign);
        pick(&mut s, &mut f, Group::System, &WiiAction::Home);
        tap(&mut s, &mut f, &[One, Two]);
        assert_eq!(
            dialog(&s).choices(&f.ctx()),
            [
                WiiChoice::Move,
                WiiChoice::KeepBoth,
                WiiChoice::When,
                WiiChoice::Cancel
            ]
        );
        choose(&mut s, &mut f, choice);
        let home = does(&f, "standard", Trigger::press(&[Home]));
        assert_eq!(home == Some(WiiAction::Home), kept, "{choice:?}");
        assert_eq!(
            does(&f, "standard", Trigger::press(&[One, Two])),
            Some(WiiAction::Home)
        );
        // The focus is on the control that changed.
        let at = &s.settings_rows(&f.ctx())[s.settings_row];
        assert_eq!((&*at.title, &*at.value), ("1 + 2", "Home"));
    }
}

#[test]
fn impossible_combinations_are_refused() {
    use Button::*;
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    ok_on(&mut s, &mut f, WiiRow::Assign);
    pick(&mut s, &mut f, Group::Media, &WiiAction::Mute);
    let note = |s: &Shell| match dialog(s) {
        WiiDialog::Press { note, seen, .. } => {
            assert_eq!(*seen, ButtonSet::EMPTY);
            *note
        }
        d => panic!("{d:?}"),
    };
    tap(&mut s, &mut f, &[A, B, One, Two]);
    assert!(note(&s).unwrap().contains("three"));
    tap(&mut s, &mut f, &[A, ClassicA]);
    assert!(note(&s).unwrap().contains("one controller"));
    // The Nunchuk is part of the remote.
    tap(&mut s, &mut f, &[B, Z]);
    assert!(matches!(dialog(&s), WiiDialog::Confirm { .. }));

    // Any other remote's Back or OK leaves this without the Wii Remote.
    go(&mut s, &mut f, &[Back]);
    assert!(matches!(dialog(&s), WiiDialog::Press { .. }));
    go(&mut s, &mut f, &[Ok]);
    assert!(matches!(dialog(&s), WiiDialog::Actions { .. }));
}

#[test]
fn one_control_can_be_changed_moved_and_removed() {
    use Button::*;
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    ok_on(&mut s, &mut f, WiiRow::Profile(0));
    let standard = f.sys.wii.config.get("standard").unwrap().clone();
    let row_of = |f: &Fixture, t: Trigger| {
        let p = f.sys.wii.config.get("standard").unwrap();
        WiiRow::Control(controls(p).iter().position(|x| *x == t).unwrap())
    };

    // 1 opens options; let it open an app instead.
    let one = Trigger::press(&[One]);
    let id = row_of(&f, one);
    ok_on(&mut s, &mut f, id);
    choose(&mut s, &mut f, WiiChoice::ChangeAction);
    assert!(
        matches!(dialog(&s), WiiDialog::Groups { index, .. } if Group::ALL[*index] == Group::Navigation),
        "opens on what it does now"
    );
    pick(
        &mut s,
        &mut f,
        Group::Apps,
        &WiiAction::Launch("youtube".into()),
    );
    // The control is known: nothing to press, no "When".
    assert_eq!(
        dialog(&s).choices(&f.ctx()),
        [WiiChoice::Replace, WiiChoice::Cancel]
    );
    go(&mut s, &mut f, &[Ok]);
    assert_eq!(row(&s, &f, id).value, "Open YouTube");

    // Quick settings is on "Hold Home": give it to "Hold B" — still held.
    let id = row_of(&f, Trigger::hold(&[Home]));
    ok_on(&mut s, &mut f, id);
    choose(&mut s, &mut f, WiiChoice::ChangeButton);
    tap(&mut s, &mut f, &[B]);
    go(&mut s, &mut f, &[Ok]);
    assert_eq!(does(&f, "standard", Trigger::hold(&[Home])), None);
    assert_eq!(
        does(&f, "standard", Trigger::hold(&[B])),
        Some(WiiAction::Quick)
    );

    // Take Home off the Home button: allowed, and the way out is named.
    let id = row_of(&f, Trigger::press(&[Home]));
    ok_on(&mut s, &mut f, id);
    let e = choose(&mut s, &mut f, WiiChoice::Remove);
    assert!(matches!(&e[..], [Effect::Toast(t)] if t.contains("Holding Home")));

    // Reset puts everything back, after a question.
    ok_on(&mut s, &mut f, WiiRow::Reset);
    choose(&mut s, &mut f, WiiChoice::Reset);
    assert_eq!(*f.sys.wii.config.get("standard").unwrap(), standard);
    assert!(row(&s, &f, WiiRow::Reset).disabled);
}

#[test]
fn profiles_are_used_copied_renamed_and_deleted() {
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    ok_on(&mut s, &mut f, WiiRow::Profile(2));
    ok_on(&mut s, &mut f, WiiRow::Use);
    assert_eq!(f.sys.wii.config.active().id, "pointer");
    assert_eq!(row(&s, &f, WiiRow::Use).kind, RowKind::Info);
    // The shipped ones cannot be renamed or deleted.
    assert!(!has(&s, &f, WiiRow::Rename) && !has(&s, &f, WiiRow::Delete));

    // How the hand and the stick behave.
    ok_on(&mut s, &mut f, WiiRow::Hand);
    go(&mut s, &mut f, &[Right, Ok]);
    ok_on(&mut s, &mut f, WiiRow::Stick);
    go(&mut s, &mut f, &[Right, Ok]);
    ok_on(&mut s, &mut f, WiiRow::Sideways);
    let p = f.sys.wii.config.get("pointer").unwrap();
    assert_eq!(
        (p.hand, p.stick, p.sideways),
        (Hand::Never, StickUse::Pointer, true)
    );

    // A copy: a name is offered, and its page opens.
    ok_on(&mut s, &mut f, WiiRow::Duplicate);
    assert!(s.text_mode());
    let WiiDialog::Name { osk, .. } = dialog(&s) else {
        panic!()
    };
    assert_eq!(osk.text(), "Pointer and mouse 2");
    // The typed letter moves the focus to "Save"; OK saves.
    go(&mut s, &mut f, &[Char('!'), Ok]);
    assert_eq!(s.wii_page(), Some(&WiiPage::Profile("user-1".into())));
    assert_eq!(
        s.wii_title(&f.ctx(), &english).as_deref(),
        Some("Pointer and mouse 2!")
    );
    ok_on(&mut s, &mut f, WiiRow::Use);
    ok_on(&mut s, &mut f, WiiRow::Rename);
    go(&mut s, &mut f, &[Erase, Char('x'), Ok]);
    assert_eq!(
        f.sys.wii.config.get("user-1").unwrap().name,
        "Pointer and mouse 2x"
    );
    // Deleting asks, leads back to the list, and something else is used.
    ok_on(&mut s, &mut f, WiiRow::Delete);
    choose(&mut s, &mut f, WiiChoice::Delete);
    assert_eq!(s.wii_page(), Some(&WiiPage::Buttons));
    assert!(f.sys.wii.config.get("user-1").is_none());
    assert_eq!(f.sys.wii.config.active().id, Builtin::Standard.id());

    // There is an end to it.
    for n in 0..crate::wiimote::config::MAX_USER_PROFILES {
        f.sys.wii.config.duplicate("tv", &format!("T{n}")).unwrap();
    }
    ok_on(&mut s, &mut f, WiiRow::Profile(1));
    ok_on(&mut s, &mut f, WiiRow::Duplicate);
    let e = go(&mut s, &mut f, &[Char('x'), Ok]);
    assert!(matches!(&e[..], [Effect::Toast(t)] if t.contains("Delete one")));
}

#[test]
fn a_copy_is_named_in_the_language_of_the_tv() {
    let mut f = connected();
    let mut s = open(&mut f);
    s.tr = |text| match text {
        "Pointer and mouse" => "指针和鼠标".into(),
        t => t.into(),
    };
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    ok_on(&mut s, &mut f, WiiRow::Profile(2));
    ok_on(&mut s, &mut f, WiiRow::Duplicate);
    let WiiDialog::Name { osk, .. } = dialog(&s) else {
        panic!()
    };
    assert_eq!(osk.text(), "指针和鼠标 2");
    let saved = f.sys.wii.config.duplicate("pointer", "指针和鼠标 2");
    s.handle(Back, &f.ctx());
    ok_on(&mut s, &mut f, WiiRow::Duplicate);
    let WiiDialog::Name { osk, .. } = dialog(&s) else {
        panic!()
    };
    assert_eq!(osk.text(), "指针和鼠标 3");
    // A profile of the user's own keeps the name they gave it.
    s.handle(Back, &f.ctx());
    s.handle(Back, &f.ctx());
    f.sys
        .wii
        .config
        .rename(&saved.unwrap(), "Pointer and mouse");
    ok_on(&mut s, &mut f, WiiRow::Profile(5));
    ok_on(&mut s, &mut f, WiiRow::Rename);
    let WiiDialog::Name { osk, .. } = dialog(&s) else {
        panic!()
    };
    assert_eq!(osk.text(), "Pointer and mouse");
}

#[test]
fn hands_off_has_nothing_to_set_up() {
    let mut f = connected();
    // Buttons it was given by hand do nothing: they are not shown.
    let p = f.sys.wii.config.get_mut("hands-off").unwrap();
    p.assign(Trigger::press(&[Button::Home]), WiiAction::Home, true);
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    assert!(!row(&s, &f, WiiRow::Assign).disabled);
    ok_on(&mut s, &mut f, WiiRow::Profile(4));
    assert_eq!(s.wii_page(), Some(&WiiPage::Profile("hands-off".into())));
    for id in [
        WiiRow::Assign,
        WiiRow::Control(0),
        WiiRow::Hand,
        WiiRow::Stick,
        WiiRow::Sideways,
        // A copy would do as little, whatever is set up in it.
        WiiRow::Duplicate,
    ] {
        assert!(!has(&s, &f, id), "{id:?}");
    }
    let about = row(&s, &f, WiiRow::HandsOff);
    assert_eq!(about.kind, RowKind::Info);
    assert!(ok_on(&mut s, &mut f, WiiRow::HandsOff).is_empty());
    assert!(s.overlay().is_none());
    // It can be put right, and used.
    assert!(!row(&s, &f, WiiRow::Reset).disabled);
    ok_on(&mut s, &mut f, WiiRow::Reset);
    choose(&mut s, &mut f, WiiChoice::Reset);
    assert!(!f.sys.wii.config.get("hands-off").unwrap().is_changed());
    assert!(!has(&s, &f, WiiRow::Reset));
    ok_on(&mut s, &mut f, WiiRow::Use);
    assert_eq!(f.sys.wii.config.active().id, "hands-off");
    go(&mut s, &mut f, &[Back]);
    assert!(row(&s, &f, WiiRow::Assign).disabled);
    ok_on(&mut s, &mut f, WiiRow::Assign);
    assert!(s.overlay().is_none());
}

#[test]
fn the_profile_the_remote_switched_to_is_the_one_in_use() {
    let mut f = connected();
    let mut s = open(&mut f);
    let used = |s: &Shell, f: &Fixture| -> Vec<(usize, String)> {
        (0..5)
            .map(|i| (i, row(s, f, WiiRow::Profile(i)).value))
            .filter(|(_, v)| !v.is_empty())
            .collect()
    };
    // In another place it uses another one: not switched, set up so.
    status(&mut f).remotes[0].profile = "tv".into();
    assert_eq!(row(&s, &f, WiiRow::Buttons).value, "CatosTV");
    // "Next button profile" was pressed.
    let switched = |f: &mut Fixture, yes| {
        status(f).remotes[0].switched = yes;
        status(f).remotes[0].switched_anywhere = yes;
    };
    switched(&mut f, true);
    assert_eq!(row(&s, &f, WiiRow::Buttons).value, "TV navigation");
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    assert_eq!(
        used(&s, &f),
        [(0, "Default".to_string()), (1, "In use".to_string())]
    );
    // The button is set up in the profile that is in use.
    ok_on(&mut s, &mut f, WiiRow::Assign);
    let WiiDialog::Groups { change, .. } = dialog(&s) else {
        panic!()
    };
    assert_eq!(change.profile, "tv");
    s.handle(Back, &f.ctx());
    ok_on(&mut s, &mut f, WiiRow::Profile(1));
    assert_eq!(row(&s, &f, WiiRow::Use).kind, RowKind::Primary);
    go(&mut s, &mut f, &[Back]);
    // The default can be used again without the remote's button: the service
    // forgets what was picked.
    ok_on(&mut s, &mut f, WiiRow::Profile(0));
    assert_eq!(row(&s, &f, WiiRow::Use).kind, RowKind::Primary);
    assert_eq!(
        ok_on(&mut s, &mut f, WiiRow::Use),
        [Effect::Wii(WiiEffect::Unpick)]
    );
    switched(&mut f, false);
    let first = row(&s, &f, WiiRow::Use);
    assert_eq!((first.kind, &*first.value), (RowKind::Info, "In use"));
    // The same when it was pressed in an app, on whichever remote: here the
    // default is in use all the time.
    let mut second = status(&mut f).remotes[0].clone();
    second.id = 2;
    second.owner = false;
    second.switched_anywhere = true;
    status(&mut f).remotes.push(second);
    let first = row(&s, &f, WiiRow::Use);
    assert_eq!(first.kind, RowKind::Primary);
    assert_ne!(first.subtitle, "", "it says why");
    assert_eq!(
        ok_on(&mut s, &mut f, WiiRow::Use),
        [Effect::Wii(WiiEffect::Unpick)]
    );
    status(&mut f).remotes.pop();
    switched(&mut f, true);
    go(&mut s, &mut f, &[Back]);
    // All the way round, or gone: the default is in use.
    status(&mut f).remotes[0].profile = "standard".into();
    assert_eq!(used(&s, &f), [(0, "In use".to_string())]);
    status(&mut f).remotes[0].profile = "user-9".into();
    assert_eq!(used(&s, &f), [(0, "In use".to_string())]);
    status(&mut f).remotes.clear();
    assert_eq!(used(&s, &f), [(0, "In use".to_string())]);
}

#[test]
fn an_app_can_have_its_own_profile() {
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    ok_on(&mut s, &mut f, WiiRow::Apps);
    assert_eq!(row(&s, &f, WiiRow::App(1)).value, "Default");
    ok_on(&mut s, &mut f, WiiRow::App(1));
    go(&mut s, &mut f, &[Right, Right]);
    assert_eq!(row(&s, &f, WiiRow::App(1)).value, "TV navigation");
    assert_eq!(f.sys.wii.config.for_app(Some("youtube")).id, "tv");
    assert_eq!(f.sys.wii.config.for_app(Some("steam")).id, "standard");
    go(&mut s, &mut f, &[Left, Left, Ok]);
    assert!(f.sys.wii.config.apps.is_empty());
    // Hidden apps stay hidden here too.
    f.prefs.hidden_apps.push("youtube".into());
    assert_ne!(row(&s, &f, WiiRow::App(1)).title, "YouTube");
}

// ------------------------------------------------------------------- test

#[test]
fn the_test_page() {
    use Button::*;
    let mut f = connected();
    let mut s = open(&mut f);
    ok_on(&mut s, &mut f, WiiRow::Test);
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Test);
    // The remote's own buttons …
    assert!(tap(&mut s, &mut f, &[A, B, Home, Up]).is_empty());
    assert_eq!(
        tap(&mut s, &mut f, &[One, Two]),
        [
            Effect::Wii(WiiEffect::Rumble(1)),
            Effect::Wii(WiiEffect::Lights(1))
        ]
    );
    // … or the buttons on the screen, for every other remote.
    assert_eq!(
        choose(&mut s, &mut f, WiiChoice::Rumble),
        [Effect::Wii(WiiEffect::Rumble(1))]
    );
    // The picture on the screen does the same.
    assert_eq!((s.wii_tried.rumble, s.wii_tried.lights), (2, 1));
    // Holding B leaves; a short press does not.
    let hold = |s: &mut Shell, f: &mut Fixture, now: f64, held: bool| {
        let b = if held {
            ButtonSet::from(B)
        } else {
            ButtonSet::EMPTY
        };
        status(f).remotes[0].buttons = b;
        s.on_wii_status(now, &f.sys);
    };
    hold(&mut s, &mut f, 1.0, true);
    hold(&mut s, &mut f, 1.5, true);
    hold(&mut s, &mut f, 1.6, false);
    hold(&mut s, &mut f, 2.3, true);
    assert!(s.overlay().is_some());
    hold(&mut s, &mut f, 3.4, true);
    assert!(s.overlay().is_none());
    // The remote went away while it was tested: nothing to rumble.
    ok_on(&mut s, &mut f, WiiRow::Test);
    status(&mut f).remotes.clear();
    s.on_wii_status(9.0, &f.sys);
    assert!(choose(&mut s, &mut f, WiiChoice::Rumble).is_empty());
    assert!(tap(&mut s, &mut f, &[One]).is_empty());
    assert_eq!((s.wii_tried.rumble, s.wii_tried.lights), (2, 1));
}

#[test]
fn the_remote_is_only_listened_to_while_its_dialog_is_on_top() {
    let mut f = connected();
    let mut s = open(&mut f);
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Live, "live infrared state");
    ok_on(&mut s, &mut f, WiiRow::Buttons);
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Off);
    ok_on(&mut s, &mut f, WiiRow::Assign);
    pick(&mut s, &mut f, Group::Media, &WiiAction::Mute);
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Buttons);
    // A phone asks to pair: the remote has to be able to answer that.
    f.sys.kde = vec![crate::kdeconnect::KdeDevice {
        id: "phone".into(),
        name: "Phone".into(),
        pair_requested_by_peer: true,
        ..Default::default()
    }];
    s.on_kde_requests(&f.ctx());
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Off);
    go(&mut s, &mut f, &[Back]);
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Buttons);
    // Control Center, the volume panel, Home.
    s.handle(Quick, &f.ctx());
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Off);
    s.handle(Home, &f.ctx());
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Off);
    // Nobody is there: nothing to keep fresh.
    status(&mut f).remotes.clear();
    let s = open(&mut f);
    assert_eq!(s.wii_watch(&f.sys), WiiWatch::Off);
}

/// Every text of these pages, for the catalogues (see the GUI's own test).
#[test]
fn every_row_has_an_icon_or_is_a_heading_or_an_app() {
    let mut f = connected();
    f.sys.wii.config.duplicate("game", "Mine").unwrap();
    let mut s = open(&mut f);
    let mut seen = 0;
    for page in [
        WiiPage::Main,
        WiiPage::Pointer,
        WiiPage::Buttons,
        WiiPage::Profile("user-1".into()),
        WiiPage::Apps,
    ] {
        s.wii_pages.push((page, 0));
        for r in s.settings_rows(&f.ctx()) {
            let RowId::Wii(id) = r.id else { panic!() };
            assert!(!r.title.is_empty(), "{id:?}");
            assert_eq!(
                id.icon().is_none(),
                matches!(id, WiiRow::Heading(_) | WiiRow::App(_)),
                "{id:?}"
            );
            seen += 1;
        }
    }
    assert!(seen > 60, "{seen}");
}

/// Somebody presses anything anywhere on these pages, while remotes come and
/// go. Nothing breaks, whatever is saved can be read again, and Back always
/// leads out.
#[test]
fn whatever_is_pressed_on_these_pages() {
    for evening in 1..=20u32 {
        let mut seed = evening.wrapping_mul(2_654_435_769);
        let mut any = move |n: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % n
        };
        let mut f = connected();
        let mut s = open(&mut f);
        let mut now = 1.0;
        for _ in 0..500 {
            match any(24) {
                0..=3 => _ = go(&mut s, &mut f, &[Down]),
                4 => _ = go(&mut s, &mut f, &[Up]),
                5 | 6 => _ = go(&mut s, &mut f, &[Right]),
                7 => _ = go(&mut s, &mut f, &[Left]),
                8..=12 => _ = go(&mut s, &mut f, &[Ok]),
                13 => _ = go(&mut s, &mut f, &[Back]),
                14..=16 => {
                    let i = any(24);
                    let target = match any(6) {
                        0 | 1 => Target::SettingsRow(i),
                        2 => match any(5) {
                            0 => Target::QuickLevel(i, any(101) as u8),
                            1 => Target::SettingsColour(i, any(12)),
                            _ => Target::SettingsLevel(i, any(101) as u8),
                        },
                        3 => Target::OverlayKey(any(5), any(10)),
                        4 if any(4) == 0 => Target::Outside,
                        _ => Target::Item(i),
                    };
                    let effects = s.pointer(target, any(3) > 0, &f.ctx());
                    apply(&mut f, effects);
                    s.clamp(&f.ctx());
                }
                17 | 18 => {
                    let b = Button::ALL[any(Button::ALL.len())];
                    let both = [b, Button::ALL[any(11)]];
                    _ = tap(&mut s, &mut f, &both[..any(2) + 1]);
                }
                19 => s.on_wii_pair(match any(4) {
                    0 => PairEvent::Found,
                    1 => PairEvent::Connected(MAC.into()),
                    2 => PairEvent::Failed(PairError::NotFound),
                    _ => PairEvent::Failed(PairError::NoDriver),
                }),
                20 => {
                    // It is switched off, forgotten, or there again.
                    let here = any(2) == 0;
                    match any(3) {
                        0 => (f.sys.bt_devices, f.sys.bt_details) = Default::default(),
                        _ => paired(&mut f, here),
                    }
                    if let Some(s) = &mut f.sys.wii.status {
                        s.remotes = if here { vec![remote()] } else { vec![] };
                    }
                }
                21 => {
                    if any(6) == 0 {
                        f.sys.wii.status = match f.sys.wii.status {
                            Some(_) => None,
                            None => fixture().sys.wii.status,
                        };
                    }
                }
                _ => {
                    now += [0.1, 1.0, 5.0][any(3)];
                    let place = |n: usize| n as f64 / 10.0 - 0.5;
                    let aim = (any(3) > 0).then(|| Aim {
                        x: place(any(11)),
                        y: place(any(11)),
                    });
                    let e = [Extension::None, Extension::Nunchuk, Extension::Classic][any(3)];
                    let switched = any(3) == 0;
                    if let Some(r) = (f.sys.wii.status.as_mut()).and_then(|s| s.remotes.first_mut())
                    {
                        r.bar = aim.is_some();
                        r.aim = aim;
                        r.extension = e;
                        r.switched = switched;
                        r.switched_anywhere = switched || any(3) == 0;
                        r.battery = [None, Some(0), Some(4)][any(3)];
                    }
                    s.on_wii_status(now, &f.sys);
                }
            }
            if f.sys.wii.status.is_none() && any(3) == 0 {
                f.sys.wii.status = fixture().sys.wii.status;
            }
            let ctx = f.ctx();
            s.clamp(&ctx);
            let rows = s.settings_rows(&ctx);
            assert!(rows.is_empty() || s.settings_row < rows.len());
            if let Some(Overlay::Wii(d)) = s.overlay() {
                let choices = d.choices(&ctx);
                assert!(!choices.is_empty() || s.wii_len(d, &ctx) > 0, "{d:?}");
            }
            if s.wii_page().is_none() && s.overlay().is_none() {
                // Out of it, or on another page.
                s = open(&mut f);
            }
        }
        for _ in 0..60 {
            go(&mut s, &mut f, &[Back]);
            now += 2.0;
            s.on_wii_status(now, &f.sys);
        }
        assert!(
            s.overlay().is_none() && s.wii_page().is_none(),
            "{:?}",
            s.overlay()
        );
    }
}
