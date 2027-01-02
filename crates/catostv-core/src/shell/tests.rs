use super::*;
use crate::apps::{self, AppSource};
use crate::audio::{SinkKind, VolumeState};
use crate::bluetooth::BluetoothStatus;
use crate::display::DisplayPrefs;
use crate::prefs::UiPrefs;
use crate::settings::{AppView, SystemSnapshot};

mod programs_flow;
mod recents_flow;
mod services_flow;
mod wii_flow;

struct Fixture {
    apps: Vec<AppView>,
    sys: SystemSnapshot,
    prefs: UiPrefs,
    display: DisplayPrefs,
    media: crate::fin::Media,
    running: crate::running::Running,
}

const RANDR: &str = "HDMI-A-1 \"Samsung (HDMI-A-1)\"\n  Enabled: yes\n  Modes:\n    1920x1080 px, 60.000000 Hz\n    3840x2160 px, 60.000000 Hz (preferred, current)\n    3840x2160 px, 30.000000 Hz\n  Scale: 1.000000\n";

impl Fixture {
    fn new() -> Self {
        // A fixed set of six apps (the v0.3 defaults), independent of the
        // shipped registry so registry edits do not reshuffle these tests.
        let apps = [
            ("Jellyfin", "media", "violet"),
            ("YouTube", "play", "red"),
            ("Steam", "game", "blue"),
            ("Spotify", "music", "green"),
            ("Moonlight", "stream", "sky"),
            ("Firefox", "browser", "orange"),
        ]
        .into_iter()
        .map(|(name, icon, accent)| apps::AppEntry {
            id: name.to_lowercase(),
            name: name.into(),
            subtitle: String::new(),
            icon: icon.into(),
            accent: accent.into(),
            command: name.to_lowercase(),
            singleton: true,
            icon_path: None,
            source: apps::AppSource::Configured,
        })
        .map(|entry| AppView {
            entry,
            installed: true,
            running: false,
        })
        .collect();
        Self {
            apps,
            sys: SystemSnapshot {
                wifi_on: Some(true),
                bluetooth: BluetoothStatus {
                    available: true,
                    powered: false,
                },
                volume: Some(VolumeState {
                    percent: 40,
                    muted: false,
                }),
                ..SystemSnapshot::default()
            },
            prefs: UiPrefs::default(),
            display: DisplayPrefs::default(),
            media: crate::fin::Media::default(),
            running: Default::default(),
        }
    }
    fn ctx(&self) -> ShellContext<'_> {
        ShellContext {
            media: &self.media,
            running: &self.running,
            apps: &self.apps,
            sys: &self.sys,
            prefs: &self.prefs,
            display: &self.display,
        }
    }
}

fn press(s: &mut Shell, f: &Fixture, actions: &[Action]) -> Vec<Effect> {
    let mut all = Vec::new();
    for a in actions {
        all.extend(s.handle(*a, &f.ctx()));
    }
    all
}

#[test]
fn store_catos_apps_have_native_actions_without_flatpak() {
    let mut f = Fixture::new();
    f.sys.appliance = true;
    let mut s = Shell::new();
    s.open_page(Page::Store);
    assert!(press(&mut s, &f, &[Action::Down, Action::Right, Action::Ok]).is_empty());
    assert_eq!(s.current_store_cat(), StoreCat::CatosApps);
    let items = s.store_items(&f.ctx());
    assert_eq!(
        items
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["Catfyn", "CatTube"]
    );
    assert!(s.store_installed(&f.ctx(), &items[0].id));
    assert!(!s.store_installed(&f.ctx(), &items[1].id));
    assert_eq!(
        press(&mut s, &f, &[Action::Right, Action::Ok]),
        [Effect::CopyCatosRepository(CatosApp::Catfyn)]
    );
    assert_eq!(
        press(&mut s, &f, &[Action::Left, Action::Ok]),
        [Effect::OpenCatosApp(CatosApp::Catfyn)]
    );
    assert!(press(&mut s, &f, &[Action::Right, Action::Ok]).is_empty());
    assert_eq!(
        press(&mut s, &f, &[Action::Ok]),
        [Effect::CopyCatosRepository(CatosApp::CatTube)]
    );
}

#[test]
fn store_catos_app_package_actions_require_catalog_and_respect_hidden_apps() {
    let mut f = Fixture::new();
    f.sys.appliance = true;
    for app in [CatosApp::CatTube, CatosApp::Catremio] {
        f.apps.push(AppView {
            entry: app.local_entry(app.id().into()),
            installed: true,
            running: false,
        });
    }
    let mut s = Shell::new();
    s.open_page(Page::Store);
    press(&mut s, &f, &[Action::Down]);
    let items = s.store_items(&f.ctx());
    assert_eq!(items.len(), 3);
    assert_eq!(s.actions_for(&items[2], &f.ctx()), [StoreAction::Open]);
    s.catos_store.bundled_cattube = Some((
        "cattube".into(),
        catos_apps::Version::parse("1.0.4").unwrap(),
    ));
    s.catos_store.packages.push(first_party::PackageUpdate {
        app: first_party::App::CatTube,
        installed: None,
        available: "1.0.5-1".into(),
        update_available: false,
    });
    assert_eq!(
        s.catos_updates(&f.ctx()).collect::<Vec<_>>(),
        [CatosApp::CatTube]
    );
    assert_eq!(
        s.actions_for(&items[1], &f.ctx()),
        [
            StoreAction::Open,
            StoreAction::CopyRepository,
            StoreAction::UpdateCatos
        ]
    );
    assert_eq!(
        s.store_update_items(&f.ctx()),
        [
            StoreUpdateItem::Check,
            StoreUpdateItem::CatosApp(CatosApp::CatTube)
        ]
    );
    assert!(s.pointer(Target::StoreItem(1), true, &f.ctx()).is_empty());
    assert_eq!(
        s.pointer(Target::Item(2), true, &f.ctx()),
        [Effect::InstallCatosApp(first_party::App::CatTube)]
    );
    s.catos_store.packages[0].available = "1.0.3-1".into();
    assert_eq!(
        s.actions_for(&items[1], &f.ctx()),
        [StoreAction::Open, StoreAction::CopyRepository]
    );
    s.catos_store.packages[0].available = "1.0.4-2".into();
    assert_eq!(
        s.actions_for(&items[1], &f.ctx())[2],
        StoreAction::InstallPackage
    );
    f.prefs.hidden_apps = vec!["cattube".into(), "catremio".into()];
    assert_eq!(s.store_items(&f.ctx()).len(), 1);
    assert!(s.actions_for(&items[1], &f.ctx()).is_empty());
    assert!(s.actions_for(&items[2], &f.ctx()).is_empty());
}

#[test]
fn store_updates_remote_and_pointer_navigation_keep_notes_and_actions_in_store() {
    let mut f = Fixture::new();
    f.sys.flatpak_available = true;
    f.sys.updates.apps_check = Some(Result::Ok(vec![crate::flatpak::AppUpdate {
        id: "tv.kodi.Kodi".into(),
        name: "Kodi".into(),
        version: "22.0".into(),
        notes: vec!["Playback fixes".into()],
    }]));
    let mut s = Shell::new();
    s.open_page(Page::Store);
    let category = STORE_CATS
        .iter()
        .position(|c| *c == StoreCat::Updates)
        .unwrap();
    for _ in 0..category {
        press(&mut s, &f, &[Action::Down]);
    }
    assert_eq!(s.current_store_cat(), StoreCat::Updates);
    assert!(!s.store_grid);
    press(&mut s, &f, &[Action::Right]);
    assert_eq!(press(&mut s, &f, &[Action::Ok]), [Effect::CheckAppUpdates]);
    assert_eq!(
        press(&mut s, &f, &[Action::Down, Action::Ok]),
        [Effect::UpdateApps]
    );
    assert!(press(&mut s, &f, &[Action::Down, Action::Ok]).is_empty());
    assert!(matches!(
        s.overlay(),
        Some(Overlay::AppUpdateNotes { app: 0, .. })
    ));
    press(&mut s, &f, &[Action::Back]);
    assert_eq!(s.page, Page::Store);
    assert_eq!(s.store_index, 2);
    press(&mut s, &f, &[Action::Left]);
    assert!(!s.store_grid);
    s.pointer(Target::StoreItem(2), true, &f.ctx());
    assert!(matches!(
        s.overlay(),
        Some(Overlay::AppUpdateNotes { app: 0, .. })
    ));
    press(&mut s, &f, &[Action::Back]);
    s.pointer(Target::StoreItem(0), false, &f.ctx());
    press(&mut s, &f, &[Action::Up]);
    assert!(s.top_focus);
}

#[test]
fn store_update_busy_empty_and_failed_states_reject_stale_actions() {
    let mut f = Fixture::new();
    f.sys.flatpak_available = true;
    f.sys.updates.apps_check = Some(Result::Ok(vec![crate::flatpak::AppUpdate {
        id: "tv.kodi.Kodi".into(),
        name: "Kodi".into(),
        version: "22.0".into(),
        notes: vec![],
    }]));
    let mut s = Shell::new();
    s.open_page(Page::Store);
    s.store_cat = STORE_CATS
        .iter()
        .position(|c| *c == StoreCat::Updates)
        .unwrap();
    for installing in [false, true] {
        f.sys.updates.apps_checking = !installing;
        f.sys.updates.apps_installing = installing;
        assert!(s.pointer(Target::StoreItem(0), true, &f.ctx()).is_empty());
        assert!(s.pointer(Target::StoreItem(1), true, &f.ctx()).is_empty());
    }
    f.sys.updates.apps_installing = false;
    s.pointer(Target::StoreItem(2), true, &f.ctx());
    f.sys.updates.apps_check = Some(Result::Ok(vec![]));
    s.clamp(&f.ctx());
    assert!(s.overlay().is_none());
    assert_eq!(s.store_index, 0);
    assert_eq!(s.store_update_items(&f.ctx()), [StoreUpdateItem::Check]);
    assert!(s.pointer(Target::StoreItem(1), true, &f.ctx()).is_empty());
    f.sys.updates.apps_check = Some(Err("Offline".into()));
    assert_eq!(
        s.pointer(Target::StoreItem(0), true, &f.ctx()),
        [Effect::CheckAppUpdates]
    );
    f.sys.flatpak_available = false;
    s.clamp(&f.ctx());
    assert!(!s.store_grid);
    assert!(s.pointer(Target::StoreItem(0), true, &f.ctx()).is_empty());
}

fn pin_digits(shell: &mut Shell, f: &Fixture, digits: &str) -> Vec<Effect> {
    digits
        .chars()
        .flat_map(|digit| shell.handle(Action::Char(digit), &f.ctx()))
        .collect()
}
#[test]
fn steam_opens_in_a_window_or_in_big_picture() {
    let mut f = Fixture::new();
    let i = f.apps.len();
    f.apps.push(f.apps[0].clone());
    f.apps[i].entry.command = "flatpak run com.valvesoftware.Steam".into();
    let mut s = Shell::new();
    // The other way is offered below *Open*, and remembered.
    for big in [true, false, true] {
        s.open_app_options(i, &f.ctx(), false);
        let expected = vec![Effect::SteamOpens { big }, Effect::Launch(i)];
        assert_eq!(press(&mut s, &f, &[Down, Ok]), expected);
        assert!(s.overlay().is_none());
        f.prefs.steam_big_picture = Some(big);
    }
    // Not while it runs: its games would end with it.
    f.apps[i].running = true;
    let offered = |f: &Fixture, i| {
        let options = app_options(&f.ctx(), i, false);
        let steam = |o: &AppOption| matches!(o, AppOption::OpenSteam { .. });
        options.iter().any(steam)
    };
    assert!(!offered(&f, i));
    assert!(!offered(&f, 0), "other apps have no such thing");
}

#[test]
fn moving_apps_requires_a_confirmed_pin_and_unlock_does_not_restore_them() {
    use crate::hidden_apps::{Goal, Stage};
    let mut f = Fixture::new();
    let mut shell = Shell::new();
    shell.open_app_options(0, &f.ctx(), false);
    let hide = app_options(&f.ctx(), 0, false)
        .iter()
        .position(|option| *option == AppOption::Hide)
        .unwrap();
    *shell.overlays.last_mut().unwrap().index_mut().unwrap() = hide;
    assert!(shell.handle(Action::Ok, &f.ctx()).is_empty());
    assert!(
        matches!(shell.overlay(),Some(Overlay::HiddenPin(entry)) if entry.stage==Stage::Create)
    );
    assert!(pin_digits(&mut shell, &f, "7391").is_empty());
    let effects = pin_digits(&mut shell, &f, "7391");
    let ticket = match effects.first() {
        Some(Effect::SaveHiddenPin { ticket, .. }) => *ticket,
        _ => panic!("PIN must be saved before moving the app"),
    };
    assert_eq!(
        shell.on_hidden_pin_granted(ticket),
        [Effect::HideApp("jellyfin".into())]
    );
    f.prefs.hidden_apps.push("jellyfin".into());
    f.prefs.hidden_pin_hash = Some("encoded".into());
    f.sys.hidden_apps.push(f.apps.remove(0));
    open_settings(&mut shell, &f, Category::Apps);
    shell.settings_row = shell
        .settings_rows(&f.ctx())
        .iter()
        .position(|row| row.id == RowId::HiddenApps)
        .unwrap();
    shell.settings_rows_focus = true;
    assert!(shell.handle(Action::Ok, &f.ctx()).is_empty());
    assert!(
        matches!(shell.overlay(),Some(Overlay::HiddenPin(entry)) if entry.goal==Goal::Browse && entry.stage==Stage::Verify)
    );
    let effects = pin_digits(&mut shell, &f, "1111");
    let ticket = match effects.first() {
        Some(Effect::CheckHiddenPin { ticket, .. }) => *ticket,
        _ => panic!("PIN must be checked"),
    };
    shell.on_hidden_pin_error(ticket, "Incorrect PIN".into(), false);
    assert!(
        !shell
            .overlays
            .iter()
            .any(|overlay| matches!(overlay, Overlay::HiddenApps { .. }))
    );
    let effects = pin_digits(&mut shell, &f, "7391");
    assert!(matches!(
        effects.first(),
        Some(Effect::CheckHiddenPin { .. })
    ));
    assert!(shell.on_hidden_pin_granted(ticket).is_empty());
    assert!(matches!(shell.overlay(), Some(Overlay::HiddenApps { .. })));
    assert_eq!(f.prefs.hidden_apps, ["jellyfin"]);
    shell.handle(Action::OkLong, &f.ctx());
    shell.handle(Action::Down, &f.ctx());
    assert_eq!(
        shell.handle(Action::Ok, &f.ctx()),
        [Effect::UnhideApp("jellyfin".into())]
    );
    assert_eq!(
        shell.handle(Action::Ok, &f.ctx()),
        [Effect::LaunchHiddenApp("jellyfin".into())]
    );
    assert!(shell.overlays.is_empty());
    f.apps[0].running = true;
    assert!(!app_options(&f.ctx(), 0, false).contains(&AppOption::Hide));
}
#[test]
fn cancelled_or_old_pin_results_cannot_reopen_the_private_list() {
    use crate::hidden_apps::Goal;
    let mut f = Fixture::new();
    f.prefs.hidden_pin_hash = Some("encoded".into());
    let mut shell = Shell::new();
    shell.request_hidden_apps(Goal::Browse, &f.ctx());
    let effects = pin_digits(&mut shell, &f, "7391");
    let ticket = match effects.first() {
        Some(Effect::CheckHiddenPin { ticket, .. }) => *ticket,
        _ => unreachable!(),
    };
    shell.handle(Action::Back, &f.ctx());
    shell.request_hidden_apps(Goal::Browse, &f.ctx());
    assert!(shell.on_hidden_pin_granted(ticket).is_empty());
    assert!(!shell.hidden_pin_pending(ticket));
    assert!(matches!(shell.overlay(), Some(Overlay::HiddenPin(_))));
    shell.go_home();
    assert!(shell.overlays.is_empty());
    shell.overlays.push(Overlay::HiddenApps { index: 0 });
    shell.handle_ipc(ShellCommand::Quick);
    shell.handle(Action::Back, &f.ctx());
    assert!(shell.overlays.is_empty());
}

#[test]
fn cast_receiver_switch_uses_saved_choice_instead_of_daemon_presence() {
    let mut f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Connect);
    s.settings_rows_focus = true;
    s.settings_row = 0;
    let rows = s.settings_rows(&f.ctx());
    assert_eq!(rows[0].id, RowId::CastReceiver);
    assert_eq!(rows[0].kind, RowKind::Toggle(Some(true)));
    assert_eq!(
        press(&mut s, &f, &[Action::Ok]),
        vec![Effect::SetCastEnabled(false)]
    );
    assert!(s.overlay().is_none());
    f.prefs.cast_enabled = false;
    f.sys.cast_running = true;
    assert_eq!(
        s.settings_rows(&f.ctx())[0].kind,
        RowKind::Toggle(Some(false))
    );
    assert_eq!(
        press(&mut s, &f, &[Action::Ok]),
        vec![Effect::SetCastEnabled(true)]
    );
}

#[test]
fn theme_changes_only_while_the_choice_is_being_edited() {
    let mut f = Fixture::new();
    let mut s = Shell::new();
    s.open_page(Page::Settings);
    s.settings_cat = Category::ALL
        .iter()
        .position(|c| *c == Category::Customization)
        .unwrap();
    s.settings_rows_focus = true;
    s.settings_row = settings::rows(Category::Customization, &f.ctx())
        .iter()
        .position(|r| r.id == RowId::Theme)
        .unwrap();
    assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
    assert!(s.settings_editing.is_some());
    assert_eq!(
        press(&mut s, &f, &[Action::Right]),
        vec![Effect::SetTheme(prefs::Theme::Flat)]
    );
    f.prefs.theme = prefs::Theme::Flat;
    assert!(
        settings::rows(Category::Customization, &f.ctx())
            .iter()
            .find(|r| r.id == RowId::HomeBackground)
            .unwrap()
            .disabled
    );
    assert_eq!(
        press(&mut s, &f, &[Action::Left]),
        vec![Effect::SetTheme(prefs::Theme::Glassy)]
    );
    f.prefs.theme = prefs::Theme::Glassy;
    assert!(
        !settings::rows(Category::Customization, &f.ctx())
            .iter()
            .find(|r| r.id == RowId::HomeBackground)
            .unwrap()
            .disabled
    );
    assert!(press(&mut s, &f, &[Action::Back]).is_empty());
    assert!(s.settings_editing.is_none());
    assert_eq!(f.prefs.accent, prefs::DEFAULT_ACCENT);
    assert!(press(&mut s, &f, &[Action::Left]).is_empty());
    assert!(!s.settings_rows_focus);
}

fn cat_index(c: Category) -> usize {
    Category::ALL.iter().position(|x| *x == c).unwrap()
}

fn open_settings(s: &mut Shell, f: &Fixture, c: Category) {
    s.handle_ipc(ShellCommand::Settings);
    s.settings_cat = 0;
    for _ in 0..cat_index(c) {
        s.handle(Action::Down, &f.ctx());
    }
    assert_eq!(s.current_category(), c);
    s.handle(Action::Right, &f.ctx());
    assert!(s.settings_rows_focus);
}

use Action::*;

#[test]
fn home_rail_launches_and_resumes() {
    let mut f = Fixture::new();
    let mut s = Shell::new();
    assert_eq!(press(&mut s, &f, &[Right, Ok]), vec![Effect::Launch(1)]);
    f.apps[1].running = true;
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::Resume(1)]);
    press(&mut s, &f, &[Right; 9]);
    assert_eq!(s.rail_index, 5);
    press(&mut s, &f, &[Left; 9]);
    assert_eq!(s.rail_index, 0);
    // There is no "running" row any more: Down does nothing on Home.
    press(&mut s, &f, &[Down]);
    assert_eq!(s.page, Page::Home);
    assert!(!s.top_focus);
}

#[test]
fn menu_key_opens_app_options() {
    let mut f = Fixture::new();
    let mut s = Shell::new();
    press(&mut s, &f, &[Options]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::AppOptions {
            app: 0,
            movable: true,
            ..
        })
    ));
    // Not running, configured app on Home: Open / Move / Cancel.
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::Launch(0)]);
    assert!(s.overlay().is_none());
    f.apps[0].running = true;
    press(&mut s, &f, &[Options]);
    assert_eq!(press(&mut s, &f, &[Down, Down, Ok]), vec![Effect::Close(0)]);
}

#[test]
fn hold_ok_picks_an_app_up_and_moves_it() {
    let f = Fixture::new();
    let mut s = Shell::new();
    press(&mut s, &f, &[Right, OkLong]);
    assert!(s.moving);
    assert!(s.overlay().is_none());
    // Carried along the row; not past either end.
    assert_eq!(
        press(&mut s, &f, &[Right]),
        vec![Effect::MoveApp { from: 1, to: 2 }]
    );
    assert_eq!(s.rail_index, 2);
    assert_eq!(
        press(&mut s, &f, &[Left, Left]),
        vec![
            Effect::MoveApp { from: 2, to: 1 },
            Effect::MoveApp { from: 1, to: 0 }
        ]
    );
    assert!(press(&mut s, &f, &[Left]).is_empty());
    // Up stays with the app; OK puts it down without opening it.
    press(&mut s, &f, &[Up]);
    assert!(s.moving && !s.top_focus);
    assert!(press(&mut s, &f, &[Ok]).is_empty());
    assert!(!s.moving);
    // Back puts it down too, Down opens its options.
    press(&mut s, &f, &[OkLong, Back]);
    assert!(!s.moving && s.page == Page::Home);
    press(&mut s, &f, &[OkLong, Down]);
    assert!(!s.moving);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::AppOptions { app: 0, .. })
    ));
}

#[test]
fn move_from_the_options_picks_the_app_up() {
    let f = Fixture::new();
    let mut s = Shell::new();
    press(&mut s, &f, &[Right, Options, Down, Ok]);
    assert!(s.moving);
    assert_eq!(s.rail_index, 1);
    // Only Home's row offers Move.
    assert!(!app_options(&f.ctx(), 1, false).contains(&AppOption::Move));
}

#[test]
fn a_picked_up_app_goes_where_the_pointer_is() {
    let f = Fixture::new();
    let mut s = Shell::new();
    press(&mut s, &f, &[Right, Options, Down, Ok]);
    assert!(s.moving);
    // Those it passes make room, at once.
    assert_eq!(
        s.pointer(Target::Rail(4), false, &f.ctx()),
        vec![Effect::MoveApp { from: 1, to: 4 }]
    );
    assert!(s.moving && s.rail_index == 4);
    assert!(s.pointer(Target::Rail(4), false, &f.ctx()).is_empty());
    // It does not get lost on the way past the tabs.
    assert!(s.pointer(Target::Top(2), false, &f.ctx()).is_empty());
    assert!(s.moving && s.page == Page::Home && !s.top_focus);
    // A click puts it down and opens nothing, wherever it is.
    assert!(s.pointer(Target::Rail(4), true, &f.ctx()).is_empty());
    assert!(!s.moving && s.rail_index == 4);
    press(&mut s, &f, &[OkLong]);
    assert!(s.pointer(Target::Top(2), true, &f.ctx()).is_empty());
    assert!(!s.moving && s.page == Page::Home && s.rail_index == 4);
    // Then the pointer picks again.
    assert!(s.pointer(Target::Rail(2), false, &f.ctx()).is_empty());
    assert_eq!(s.rail_index, 2);
}

#[test]
fn store_apps_can_be_uninstalled() {
    let mut f = Fixture::new();
    f.apps[3].entry.source = AppSource::Flatpak {
        app_id: "tv.kodi.Kodi".into(),
    };
    let mut s = Shell::new();
    press(&mut s, &f, &[Right, Right, Right, Options]);
    assert_eq!(
        press(&mut s, &f, &[Down, Down, Down, Ok]),
        vec![Effect::Uninstall(3)]
    );
    // Not while it runs.
    f.apps[3].running = true;
    assert!(!app_options(&f.ctx(), 3, false).contains(&AppOption::Uninstall));
}

#[test]
fn what_a_store_app_may_use_is_shown_and_changed() {
    use crate::permissions::{Permission, Permissions, Permit};
    let mut f = Fixture::new();
    let id = "org.sober.Game";
    f.apps[3].entry.source = AppSource::Flatpak { app_id: id.into() };
    let ask = |permit| vec![Effect::Permissions(id.into(), permit)];
    let change = |what, to| ask(Some(Permit::Change(what, to)));
    let now = |text: &str, changed| {
        let mut now = Permissions::parse(&format!("[Context]\n{text}\n"));
        now.changed = changed;
        now
    };

    let mut s = Shell::new();
    press(&mut s, &f, &[Right, Right, Right, Options]);
    assert_eq!(press(&mut s, &f, &[Down, Down, Ok]), ask(None));
    assert!(press(&mut s, &f, &[Ok]).is_empty(), "not known yet");
    s.on_permissions("org.other.App", Err("no".into()), None);
    assert!(s.permissions.is_none(), "that is another app");
    s.on_permissions(
        id,
        Result::Ok(now("shared=network;\ndevices=dri;", false)),
        None,
    );

    // OK goes round, left and right go one step.
    assert_eq!(press(&mut s, &f, &[Ok]), change(Permission::Internet, 0));
    // One change after the other.
    assert!(press(&mut s, &f, &[Down, Down, Down, Ok]).is_empty());
    s.on_permissions(id, Result::Ok(now("devices=dri;", true)), None);
    assert!(press(&mut s, &f, &[Left]).is_empty(), "no less than that");
    assert_eq!(press(&mut s, &f, &[Right]), change(Permission::Devices, 1));
    let said = s.on_permissions(
        id,
        Result::Ok(now("devices=dri;", true)),
        Some("no room".into()),
    );
    assert_eq!(said, [Effect::Toast("no room".into())]);

    // Back to what its maker asked for: only when something is changed.
    assert_eq!(
        press(&mut s, &f, &[Down, Down, Down, Down, Ok]),
        ask(Some(Permit::Reset))
    );
    s.on_permissions(id, Result::Ok(now("shared=network;", false)), None);
    s.clamp(&f.ctx());
    assert!(matches!(
        s.overlays.last(),
        Some(Overlay::Permissions { index: 5, .. })
    ));
    press(&mut s, &f, &[Back]);
    assert!(s.overlays.is_empty());
}

#[test]
fn top_bar_navigation() {
    let f = Fixture::new();
    let mut s = Shell::new();
    press(&mut s, &f, &[Up]);
    assert!(s.top_focus);
    // The bar follows focus: no OK needed to switch pages.
    press(&mut s, &f, &[Right]);
    assert_eq!(s.page, Page::Recents);
    assert!(s.top_focus);
    press(&mut s, &f, &[Right]);
    assert_eq!(s.page, Page::Apps);
    // OK (or Down) leaves the bar into the page.
    press(&mut s, &f, &[Ok]);
    assert!(!s.top_focus && s.page == Page::Apps);
    press(&mut s, &f, &[Up, Right]);
    assert_eq!(s.page, Page::Store);
    press(&mut s, &f, &[Right]);
    assert_eq!(s.page, Page::Search);
    // Back leaves the bar first, then the page.
    press(&mut s, &f, &[Back, Back]);
    assert_eq!(s.page, Page::Home);
    // No Settings tab (it lives in the Control Center); the last item is
    // the Control Center pill, which needs OK.
    press(&mut s, &f, &[Up, Right, Right, Right, Right, Right]);
    assert_eq!(s.page, Page::Search);
    press(&mut s, &f, &[Ok]);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { .. })));
}

#[test]
fn apps_grid_moves_in_two_dimensions() {
    let mut f = Fixture::new();
    // 8 apps → rows [0..6] [6..8]
    let extra = f.apps[0].clone();
    f.apps.push(extra.clone());
    f.apps.push(extra);
    let mut s = Shell::new();
    s.handle_ipc(ShellCommand::Apps);
    press(&mut s, &f, &[Right; 5]);
    assert_eq!(s.grid_index, 5);
    press(&mut s, &f, &[Down]);
    assert_eq!(
        s.grid_index, 7,
        "down into a short last row lands on the last app"
    );
    press(&mut s, &f, &[Up]);
    assert_eq!(s.grid_index, 1);
    press(&mut s, &f, &[Up]);
    assert!(s.top_focus);
    assert_eq!(s.top_index, top_index_of(Page::Apps));
}

#[test]
fn quick_panel_actions() {
    let f = Fixture::new();
    let mut s = Shell::new();
    press(&mut s, &f, &[Quick]);
    // Network and Bluetooth open their panels; the switch is the first row.
    press(&mut s, &f, &[Ok]);
    assert!(matches!(s.overlay(), Some(Overlay::QuickNetwork { .. })));
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::SetWifi(false)]);
    press(&mut s, &f, &[Back]);
    press(&mut s, &f, &[Right, Ok]);
    assert!(matches!(s.overlay(), Some(Overlay::QuickBluetooth { .. })));
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::SetBluetooth(true)]);
    press(&mut s, &f, &[Back]);
    // The VPN tile (where Mute was; the volume row mutes) opens its panel.
    assert_eq!(press(&mut s, &f, &[Down, Left, Ok]), vec![]);
    assert!(matches!(s.overlay(), Some(Overlay::QuickVpn { .. })));
    press(&mut s, &f, &[Back]);
    press(&mut s, &f, &[Down, Right, Ok]); // Power → power menu
    assert!(matches!(s.overlay(), Some(Overlay::Power { index: 0 })));
    assert_eq!(
        press(&mut s, &f, &[Down, Down, Ok]),
        vec![Effect::Power(PowerAction::PowerOff)]
    );
    press(&mut s, &f, &[Back]);
    assert!(s.overlay().is_none());
}

#[test]
fn settings_sliders_choices_and_soon_rows() {
    let f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Sound);
    // Arriving on a slider changes nothing; Left there goes back out.
    assert_eq!(press(&mut s, &f, &[Right]), vec![]);
    press(&mut s, &f, &[Left]);
    assert!(!s.settings_rows_focus);
    press(&mut s, &f, &[Right]);
    // OK starts changing it, Left/Right change it.
    assert_eq!(press(&mut s, &f, &[Ok, Left]), vec![Effect::VolumeStep(-1)]);
    assert_eq!(press(&mut s, &f, &[Right]), vec![Effect::VolumeStep(1)]);
    assert_eq!(press(&mut s, &f, &[Down, Ok]), vec![Effect::ToggleMute]);
    press(&mut s, &f, &[Back]);
    assert!(!s.settings_rows_focus);
    press(&mut s, &f, &[Back]);
    assert_eq!(s.page, Page::Home);

    // Accent: OK, then Left/Right move the ring, OK picks.
    open_settings(&mut s, &f, Category::Customization);
    s.settings_row = settings::rows(Category::Customization, &f.ctx())
        .iter()
        .position(|r| r.id == RowId::Accent)
        .unwrap();
    assert_eq!(press(&mut s, &f, &[Ok, Right]), vec![]);
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::SetAccent("periwinkle".into())]
    );
    // OK alone only starts choosing (see accent_colour_slides_then_ok_picks).
    assert_eq!(press(&mut s, &f, &[Ok]), vec![]);
    assert!(s.settings_rows_focus);

    // Updates: "Check for updates" asks for a check.
    open_settings(&mut s, &f, Category::Updates);
    assert_eq!(press(&mut s, &f, &[Down, Ok]), vec![Effect::CheckUpdates]);

    // Customization: OK, then Left/Right change the clock format and the
    // Home background.
    open_settings(&mut s, &f, Category::Customization);
    s.settings_row = settings::rows(Category::Customization, &f.ctx())
        .iter()
        .position(|r| r.id == RowId::ClockFormat)
        .unwrap();
    assert_eq!(
        press(&mut s, &f, &[Ok, Right]),
        vec![Effect::SetClock24(false)]
    );
    assert_eq!(
        press(&mut s, &f, &[Down, Ok, Right]),
        vec![Effect::SetHomeBackground("photos".into())]
    );
}

#[test]
fn power_rows_ask_for_confirmation() {
    let f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::System);
    // CatosTV, Linux kernel, IP address, Storage, Restart, Power off.
    assert_eq!(
        press(&mut s, &f, &[Down, Down, Down, Down, Down, Ok]),
        vec![]
    );
    assert!(matches!(s.overlay(), Some(Overlay::Power { index: 2 })));
    assert_eq!(press(&mut s, &f, &[Back]), vec![]);
    assert!(s.overlay().is_none());
}

#[test]
fn wifi_join_flow() {
    let f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Network);
    // Wi-Fi on: the networks are rows of the page, after Connection.
    s.wifi_scan = Scan::Busy;
    let rows = s.settings_rows(&f.ctx());
    let heading = rows.last().unwrap();
    assert_eq!(
        (heading.title.as_str(), heading.value.as_str()),
        ("Wi-Fi networks", "Looking…")
    );
    s.on_wifi_scan(Result::Ok(vec![
        WifiNetwork {
            ssid: "Home".into(),
            signal: 80,
            secure: true,
            in_use: false,
        },
        WifiNetwork {
            ssid: "Cafe".into(),
            signal: 50,
            secure: false,
            in_use: false,
        },
    ]));
    // Wi-Fi, Connection, the VPN part (heading, Add a VPN), then the networks.
    let rows = s.settings_rows(&f.ctx());
    assert_eq!(rows[4].kind, crate::settings::RowKind::Heading);
    assert_eq!(rows[4].value, "");
    let home = &rows[5];
    assert_eq!(
        (
            home.title.as_str(),
            home.subtitle.as_str(),
            home.value.as_str()
        ),
        ("Home", "Secured", "Strong")
    );
    assert_eq!(rows.len(), 7);
    // Focus never rests on a heading.
    s.settings_row = 4;
    s.clamp(&f.ctx());
    assert_eq!(s.settings_row, 5);
    s.settings_row = 0;
    // Focus steps over the headings: Wi-Fi, Connection, Add a VPN, Home, Cafe.
    assert_eq!(
        press(&mut s, &f, &[Down, Down, Down, Down, Ok]),
        vec![Effect::ConnectWifi {
            ssid: "Cafe".into(),
            password: None
        }]
    );
    s.on_wifi_connect("Cafe", Err("Could not join Cafe: timed out".into()));
    press(&mut s, &f, &[Up, Ok]);
    assert!(s.text_mode());
    let short = press(&mut s, &f, &[Char('a'), Ok]);
    assert!(matches!(&short[0], Effect::Toast(t) if t.contains("8 characters")));
    let eff = press(
        &mut s,
        &f,
        &"bcdefgh".chars().map(Char).chain([Ok]).collect::<Vec<_>>(),
    );
    assert_eq!(
        eff,
        vec![Effect::ConnectWifi {
            ssid: "Home".into(),
            password: Some("abcdefgh".into())
        }]
    );
    let done = s.on_wifi_connect("Home", Result::Ok(()));
    assert_eq!(done, vec![Effect::Toast("Connected to Home".into())]);
    assert!(s.overlay().is_none());
    assert!(!s.text_mode());
}

#[test]
fn search_finds_apps_settings_and_store() {
    let f = Fixture::new();
    let mut s = Shell::new();
    s.handle_ipc(ShellCommand::Search);
    assert!(s.text_mode());
    assert_eq!(s.search_results(&f.ctx()).len(), 6);
    for c in "vol".chars() {
        s.handle(Char(c), &f.ctx());
    }
    let hits = s.search_results(&f.ctx());
    assert!(
        matches!(
            &hits[0],
            SearchHit::Setting {
                row: RowId::Volume,
                ..
            }
        ),
        "{hits:?}"
    );
    press(&mut s, &f, &[Ok]);
    assert_eq!(s.search_focus, SearchFocus::Results);
    press(&mut s, &f, &[Ok]);
    assert_eq!(s.page, Page::Settings);
    assert_eq!(s.current_category(), Category::Sound);
    assert!(s.settings_rows_focus);

    s.handle_ipc(ShellCommand::Search);
    s.search_osk.clear();
    for c in "steam".chars() {
        s.handle(Char(c), &f.ctx());
    }
    assert_eq!(press(&mut s, &f, &[Ok, Ok]), vec![Effect::Launch(2)]);

    // Not-installed store apps are found too and open the store panel.
    s.handle_ipc(ShellCommand::Search);
    s.search_osk.clear();
    for c in "kodi".chars() {
        s.handle(Char(c), &f.ctx());
    }
    let hits = s.search_results(&f.ctx());
    assert!(
        matches!(&hits[0], SearchHit::Store(i) if i.id == "tv.kodi.Kodi"),
        "{hits:?}"
    );
    press(&mut s, &f, &[Ok, Ok]);
    assert!(matches!(s.overlay(), Some(Overlay::StoreApp { .. })));
}

#[test]
fn search_asks_catfyn_and_lists_its_results() {
    let mut f = Fixture::new();
    f.media.accounts.add(crate::jellyfin::Account {
        server: "http://10.0.0.5:8096".into(),
        server_name: "Den".into(),
        user_id: "u1".into(),
        user_name: "Ok".into(),
        token: "t".into(),
        incognito: false,
        ..Default::default()
    });
    let mut s = Shell::new();
    s.handle_ipc(ShellCommand::Search);
    s.search_osk.clear();
    assert!(
        s.handle(Char('d'), &f.ctx()).is_empty(),
        "one letter: no request"
    );
    assert_eq!(
        s.handle(Char('o'), &f.ctx()),
        vec![Effect::SearchMedia("do".into())]
    );
    let item = crate::jellyfin::Item {
        id: "s1".into(),
        kind_raw: "Series".into(),
        name: "Doraemon".into(),
        ..Default::default()
    };
    // A stale answer is ignored; the current one is listed.
    s.on_search_media("d".into(), vec![item.clone()]);
    assert!(
        !s.search_results(&f.ctx())
            .iter()
            .any(|h| matches!(h, SearchHit::Media(_)))
    );
    s.on_search_media("do".into(), vec![item.clone()]);
    let hits = s.search_results(&f.ctx());
    let pos = hits
        .iter()
        .position(|h| matches!(h, SearchHit::Media(i) if i.id == "s1"))
        .expect("Catfyn result listed");
    press(&mut s, &f, &[Right]);
    s.search_index = pos;
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::FinDetails(item)]);
}

#[test]
fn typing_anywhere_starts_a_search() {
    let f = Fixture::new();
    let mut s = Shell::new();
    s.handle_ipc(ShellCommand::Settings);
    assert!(press(&mut s, &f, &[Char('y'), Char('o')]).is_empty());
    assert_eq!(s.page, Page::Search);
    assert_eq!(s.search_osk.text(), "yo");
    assert!(s.text_mode());
    // Inside an overlay, stray characters are ignored.
    s.go_home();
    press(&mut s, &f, &[Quick, Char('x')]);
    assert_eq!(s.page, Page::Home);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { .. })));
}

#[test]
fn home_key_and_ipc_always_recover() {
    let f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Network);
    s.handle_ipc(ShellCommand::Quick);
    s.handle_ipc(ShellCommand::Power);
    assert_eq!(s.overlays.len(), 2);
    press(&mut s, &f, &[Home]);
    assert_eq!(s.page, Page::Home);
    assert!(s.overlays.is_empty());
    s.handle_ipc(ShellCommand::Quick);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { .. })));
    assert_eq!(s.handle_ipc(ShellCommand::Reload), vec![Effect::ReloadApps]);
    assert_eq!(s.handle_ipc(ShellCommand::Escape), vec![Effect::LeaveApp]);
}

#[test]
fn empty_registry_does_not_panic() {
    let mut f = Fixture::new();
    f.apps.clear();
    f.sys = SystemSnapshot::default();
    let mut s = Shell::new();
    for a in [Left, Right, Up, Down, Ok, OkLong, Back, Options] {
        s.handle(a, &f.ctx());
    }
    s.handle_ipc(ShellCommand::Apps);
    for a in [Left, Right, Up, Down, Ok, OkLong, Back] {
        s.handle(a, &f.ctx());
    }
    s.handle_ipc(ShellCommand::Settings);
    for _ in 0..Category::ALL.len() {
        for a in [Right, Ok, Down, Ok, Left, Right, Back, Down] {
            s.handle(a, &f.ctx());
        }
        s.overlays.clear();
    }
    for t in [
        Target::Rail(3),
        Target::Grid(9),
        Target::Item(4),
        Target::SettingsRow(40),
        Target::Outside,
    ] {
        s.pointer(t, true, &f.ctx());
    }
}

#[test]
fn store_browse_install_and_search() {
    let mut f = Fixture::new();
    let mut s = Shell::new();
    press(&mut s, &f, &[Up, Right, Right, Right, Ok]);
    assert_eq!(s.page, Page::Store);
    assert_eq!(s.current_store_cat(), StoreCat::Featured);
    let n = s.store_items(&f.ctx()).len();
    assert!(n >= 10, "curated catalogue is shown");
    // The sections run down a list; Right enters the grid, Left from its
    // first column comes back, Up from its first row goes to the top bar.
    press(&mut s, &f, &[Down]);
    assert_eq!(s.current_store_cat(), STORE_CATS[1]);
    press(&mut s, &f, &[Up, Right]);
    assert!(s.store_grid);
    assert_eq!(s.current_store_cat(), StoreCat::Featured);
    press(&mut s, &f, &[Left]);
    assert!(
        !s.store_grid,
        "Left from the first column returns to the sections"
    );
    press(&mut s, &f, &[Right, Up]);
    assert!(s.top_focus, "Up from the first row goes to the top bar");
    press(&mut s, &f, &[Down]);
    assert!(!s.top_focus);
    s.store_grid = true;
    s.store_index = 0;
    press(&mut s, &f, &[Right, Down]);
    assert_eq!(s.store_index, 1 + STORE_COLS);
    let item = s.store_items(&f.ctx())[s.store_index].clone();
    // The full-screen page loads its details.
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::StoreDetails(item.id.clone())]
    );
    assert!(matches!(s.overlay(), Some(Overlay::StoreApp { .. })));
    s.on_store_details(
        &item.id,
        Result::Ok(crate::flatpak::AppDetails {
            id: item.id.clone(),
            screenshots: vec!["https://a/1.png".into(), "https://a/2.png".into()],
            ..Default::default()
        }),
    );
    // Down → first screenshot (after Install), Right → second, and no
    // further; Up → back to the button.
    press(&mut s, &f, &[Down, Right, Right]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::StoreApp { index: 2, .. })
    ));
    press(&mut s, &f, &[Up]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::StoreApp { index: 0, .. })
    ));
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::StoreInstall(item.id.clone())]
    );
    assert!(s.store_job(&item.id).is_some());
    // While installing there are no buttons: OK, Up and Right do nothing
    // (no crash with nothing to move to), Back leaves.
    assert_eq!(press(&mut s, &f, &[Ok, Up, Right, Down, Left]), vec![]);
    assert!(s.overlay().is_some());
    press(&mut s, &f, &[Back]);
    assert!(s.overlay().is_none());
    // The page stays open while it installs; when it is done, focus is
    // on the button that came back.
    press(&mut s, &f, &[Ok]);
    s.on_store_details(
        &item.id,
        Result::Ok(crate::flatpak::AppDetails {
            id: item.id.clone(),
            screenshots: vec!["https://a/1.png".into(), "https://a/2.png".into()],
            ..Default::default()
        }),
    );
    press(&mut s, &f, &[Right]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::StoreApp { index: 1, .. })
    ));
    s.on_store_done(&item.id, Result::Ok(()));
    assert!(matches!(
        s.overlay(),
        Some(Overlay::StoreApp { index: 0, .. })
    ));
    press(&mut s, &f, &[Back]);
    s.on_store_job(&item.id, None);
    f.sys.flatpaks.push(crate::flatpak::InstalledApp {
        id: item.id.clone(),
        name: item.name.clone(),
        version: "1".into(),
        installation: "user".into(),
    });
    press(&mut s, &f, &[Ok]);
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::StoreOpen(item.id.clone())]
    );

    // Search category opens a keyboard and searches Flathub.
    s.store_grid = false;
    s.store_cat = STORE_CATS.len() - 1;
    press(&mut s, &f, &[Ok]);
    assert!(s.text_mode());
    let eff = press(
        &mut s,
        &f,
        &"jelly".chars().map(Char).chain([Ok]).collect::<Vec<_>>(),
    );
    // Typing jumps focus to Done, so the final OK submits.
    assert_eq!(eff, vec![Effect::StoreSearch("jelly".into())]);
    assert_eq!(s.store_results, Scan::Busy);
    s.on_store_search(Result::Ok(vec![StoreItem {
        id: "org.jellyfin.JellyfinDesktop".into(),
        name: "Jellyfin".into(),
        blurb: String::new(),
    }]));
    assert_eq!(s.store_items(&f.ctx()).len(), 1);
}

#[test]
fn display_mode_change_needs_confirmation() {
    let mut f = Fixture::new();
    f.sys.outputs = crate::display::parse_wlr_randr(RANDR);
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Display);
    press(&mut s, &f, &[Ok]);
    let modes = s.menu_modes(&f.ctx());
    assert_eq!(modes.len(), 3);
    // Nobody chose one yet: Automatic, the first.
    assert!(matches!(
        s.overlay(),
        Some(Overlay::DisplayModes { index: 0 })
    ));
    // Choose 1080p (the last entry: sorted by resolution, desc).
    let eff = press(&mut s, &f, &[Down, Down, Down, Ok]);
    let target = modes[2];
    assert_eq!(target.width, 1920);
    assert_eq!(
        eff,
        vec![Effect::SetMode {
            output: "HDMI-A-1".into(),
            mode: target
        }]
    );
    assert!(matches!(
        s.overlay(),
        Some(Overlay::DisplayConfirm { index: 1 })
    ));
    // Revert is focused, so a blind OK cannot keep a broken mode.
    // Timeout reverts.
    let eff = s.on_display_timeout();
    assert!(matches!(&eff[0], Effect::RevertMode { mode: Some(m), .. } if m.width == 3840));
    assert!(s.overlay().is_none());
    // Keep persists.
    press(&mut s, &f, &[Ok]);
    press(&mut s, &f, &[Down, Down, Down, Ok]);
    assert_eq!(
        press(&mut s, &f, &[Left, Ok]),
        vec![Effect::KeepMode {
            output: "HDMI-A-1".into(),
            mode: Some(target)
        }]
    );
    // Back on the confirmation reverts.
    press(&mut s, &f, &[Ok, Down, Down, Down, Ok]);
    assert!(matches!(
        press(&mut s, &f, &[Back])[0],
        Effect::RevertMode { .. }
    ));
}

#[test]
fn the_resolution_can_be_automatic_again() {
    let mut f = Fixture::new();
    f.sys.outputs = crate::display::parse_wlr_randr(RANDR);
    let (out, automatic) = ("HDMI-A-1".to_string(), f.sys.outputs[0].modes[1]);
    assert!(automatic.current && automatic.width == 3840);
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Display);
    // It is: nothing to do.
    assert_eq!(press(&mut s, &f, &[Ok, Ok]), vec![]);
    // The one that is set already, but for good from now on.
    let chosen = Effect::KeepMode {
        output: out.clone(),
        mode: Some(automatic),
    };
    assert_eq!(press(&mut s, &f, &[Ok, Down, Ok]), vec![chosen]);
    f.display.output = out.clone();
    f.display.mode = Some(automatic.key());
    press(&mut s, &f, &[Ok]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::DisplayModes { index: 1 })
    ));
    let back = Effect::KeepMode {
        output: out.clone(),
        mode: None,
    };
    assert_eq!(press(&mut s, &f, &[Up, Ok]), vec![back.clone()]);
    // With old graphics automatic is another one: that has to be confirmed.
    f.sys.weak_graphics = true;
    let to = press(&mut s, &f, &[Ok, Up, Ok]);
    assert!(matches!(&to[0], Effect::SetMode { mode, .. } if mode.width == 1920));
    assert_eq!(press(&mut s, &f, &[Left, Ok]), vec![back]);
}

#[test]
fn display_scale_and_picture_fit() {
    let mut f = Fixture::new();
    f.sys.outputs = crate::display::parse_wlr_randr(RANDR);
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Display);
    press(&mut s, &f, &[Down]); // Interface size
    assert_eq!(
        press(&mut s, &f, &[Ok, Right]),
        vec![Effect::SetScale {
            output: "HDMI-A-1".into(),
            percent: 125
        }]
    );
    assert_eq!(press(&mut s, &f, &[Left]), vec![], "already at the minimum");
    // A size just chosen (saved, not yet reported by the compositor) is
    // the one the next press steps from.
    f.display.output = "HDMI-A-1".into();
    f.display.scale = Some(1.25);
    assert_eq!(
        press(&mut s, &f, &[Right]),
        vec![Effect::SetScale {
            output: "HDMI-A-1".into(),
            percent: 150
        }]
    );
    press(&mut s, &f, &[Down]); // Picture fit
    assert_eq!(
        press(&mut s, &f, &[Ok, Right]),
        vec![Effect::SetSafeArea(1)]
    );
    f.display.safe_area_pct = crate::display::MAX_SAFE_AREA_PCT;
    assert_eq!(press(&mut s, &f, &[Right]), vec![]);
}

#[test]
fn bluetooth_pairing_flow() {
    let mut f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Bluetooth);
    // Radio off: pairing explains instead of scanning.
    let eff = press(&mut s, &f, &[Down, Ok]);
    assert!(matches!(&eff[0], Effect::Toast(t) if t.contains("on first")));
    f.sys.bluetooth.powered = true;
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::BtScan]);
    s.on_bt_scan(Result::Ok(vec![Device {
        address: "AA:BB:CC:DD:EE:FF".into(),
        name: "Remote".into(),
    }]));
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::BtPair("AA:BB:CC:DD:EE:FF".into())]
    );
    assert_eq!(press(&mut s, &f, &[Ok]), vec![], "busy while pairing");
    let eff = s.on_bt_paired("AA:BB:CC:DD:EE:FF", Result::Ok("Remote".into()));
    assert_eq!(eff, vec![Effect::Toast("Connected to Remote".into())]);
    assert!(s.overlay().is_none());
    // Paired devices get options.
    f.sys.bt_devices.push(Device {
        address: "AA:BB:CC:DD:EE:FF".into(),
        name: "Remote".into(),
    });
    // Rows: Bluetooth, Pair a new device, then the paired devices.
    s.settings_row = 2;
    press(&mut s, &f, &[Ok]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::BtDevice { device: 0, .. })
    ));
    assert_eq!(
        press(&mut s, &f, &[Down, Down, Ok]),
        vec![Effect::BtForget("AA:BB:CC:DD:EE:FF".into())]
    );
}

#[test]
fn audio_output_choice() {
    let mut f = Fixture::new();
    f.sys.sinks = vec![
        crate::audio::Sink {
            id: 48,
            name: "Speakers".into(),
            node_name: None,
            is_default: true,
            kind: SinkKind::Analog,
            through: None,
        },
        crate::audio::Sink {
            id: 52,
            name: "Samsung TV".into(),
            node_name: None,
            is_default: false,
            kind: SinkKind::Hdmi,
            through: None,
        },
    ];
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Sound);
    press(&mut s, &f, &[Down, Down, Ok]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::AudioOutputs { index: 0 })
    ));
    assert_eq!(press(&mut s, &f, &[Down, Ok]), vec![Effect::SetSink(52)]);
}

#[test]
fn restarting_android_needs_no_reset_confirmation_and_cannot_overlap_reset() {
    let mut fixture = Fixture::new();
    fixture.sys.android.installed = true;
    fixture.sys.android.initialized = true;
    fixture.sys.android_image = Some("atv16-vanilla".into());
    let mut shell = Shell::new();
    open_settings(&mut shell, &fixture, Category::Android);
    shell.settings_rows_focus = true;
    shell.settings_row = shell
        .settings_rows(&fixture.ctx())
        .iter()
        .position(|row| row.id == RowId::AndroidRestart)
        .unwrap();
    assert_eq!(
        press(&mut shell, &fixture, &[Action::Ok]),
        [Effect::AndroidRestart]
    );
    assert!(shell.overlays.is_empty());
    fixture.sys.android_restarting = true;
    assert!(press(&mut shell, &fixture, &[Action::Ok]).is_empty());
    let rows = shell.settings_rows(&fixture.ctx());
    assert_eq!(rows[0].value, "Restarting…");
    for id in [RowId::AndroidRestart, RowId::AndroidRepair] {
        shell.settings_row = rows.iter().position(|row| row.id == id).unwrap();
        assert!(press(&mut shell, &fixture, &[Action::Ok]).is_empty());
        assert!(shell.overlays.is_empty());
    }
    fixture.sys.android_restarting = false;
    fixture.sys.android_repairing = true;
    shell.settings_row = rows
        .iter()
        .position(|row| row.id == RowId::AndroidRestart)
        .unwrap();
    assert!(press(&mut shell, &fixture, &[Action::Ok]).is_empty());
}

#[test]
fn android_rows_trigger_setup_settings_and_apk_install() {
    let mut f = Fixture::new();
    f.sys.android.installed = true;
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Android);
    // The setup row opens the store chooser: Right = Aurora, OK
    // saves the choice and starts the setup; Back would just close it.
    assert_eq!(press(&mut s, &f, &[Ok]), vec![]);
    assert!(matches!(
        s.overlays.last(),
        Some(Overlay::StoreChoice { index: 0 })
    ));
    assert_eq!(
        press(&mut s, &f, &[Right, Ok]),
        vec![
            Effect::SetAndroidVariant("vanilla".into()),
            Effect::AndroidSetup
        ]
    );
    assert!(s.overlays.is_empty());
    f.sys.android.initialized = true;
    f.sys.android_image = Some("atv16-vanilla".into());
    assert_eq!(
        press(&mut s, &f, &[Up, Down, Ok]),
        vec![Effect::AndroidOpenSettings]
    );
    f.sys.android_restarting = true;
    assert!(press(&mut s, &f, &[Ok]).is_empty());
    f.sys.android_restarting = false;
    assert_eq!(
        press(&mut s, &f, &[Down, Ok]),
        vec![Effect::BrowseApks(None)]
    );
    let dir = |name: &str, path: &str| crate::android::FileEntry {
        name: name.into(),
        path: path.into(),
        dir: true,
    };
    s.on_apks(Result::Ok(vec![
        dir("Downloads", "/home/catostv/Downloads"),
        dir("USB", "/run/media/catostv/USB"),
    ]));
    // Open the second place, then go back up to it with Back.
    assert_eq!(
        press(&mut s, &f, &[Down, Ok]),
        vec![Effect::BrowseApks(Some("/run/media/catostv/USB".into()))]
    );
    s.on_apks(Result::Ok(vec![crate::android::FileEntry {
        name: "app.apk".into(),
        path: "/run/media/catostv/USB/app.apk".into(),
        dir: false,
    }]));
    assert_eq!(press(&mut s, &f, &[Back]), vec![Effect::BrowseApks(None)]);
    assert!(matches!(s.overlay(), Some(Overlay::ApkList { index: 1 })));
    s.on_apks(Result::Ok(vec![
        dir("Downloads", "/home/catostv/Downloads"),
        dir("USB", "/run/media/catostv/USB"),
    ]));
    press(&mut s, &f, &[Ok]);
    s.on_apks(Result::Ok(vec![crate::android::FileEntry {
        name: "app.apk".into(),
        path: "/run/media/catostv/USB/app.apk".into(),
        dir: false,
    }]));
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::InstallApk("/run/media/catostv/USB/app.apk".into())]
    );
    assert!(s.overlay().is_none());
    // Reset Android asks first: Cancel is the default, Back
    // and OK on Cancel change nothing, OK on Reset Android resets.
    assert_eq!(press(&mut s, &f, &[Down, Down, Ok]), vec![]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::RepairConfirm { index: 0 })
    ));
    assert_eq!(press(&mut s, &f, &[Right, Back]), vec![]);
    assert!(s.overlay().is_none());
    assert_eq!(press(&mut s, &f, &[Ok, Ok]), vec![]);
    assert!(s.overlay().is_none());
    assert_eq!(
        press(&mut s, &f, &[Ok, Right, Ok]),
        vec![Effect::AndroidRepair]
    );
    assert!(s.overlay().is_none());
}

#[test]
fn key_guide_closes_and_is_remembered() {
    let f = Fixture::new();
    let mut s = Shell::new();
    s.show_key_guide();
    s.show_key_guide();
    assert_eq!(s.overlays.len(), 1);
    assert_eq!(press(&mut s, &f, &[Back]), vec![Effect::KeyGuideSeen]);
    assert!(s.overlay().is_none());
}

#[test]
fn pointer_hover_focuses_and_click_activates() {
    let mut f = Fixture::new();
    let mut s = Shell::new();
    assert!(s.pointer(Target::Rail(3), false, &f.ctx()).is_empty());
    assert_eq!(s.rail_index, 3);
    assert_eq!(
        s.pointer(Target::Rail(4), true, &f.ctx()),
        vec![Effect::Launch(4)]
    );
    // Targets of another page are ignored.
    assert!(s.pointer(Target::Grid(1), true, &f.ctx()).is_empty());
    // Top bar click opens the page.
    s.pointer(Target::Top(2), true, &f.ctx());
    assert_eq!(s.page, Page::Apps);
    // Overlay items and outside clicks.
    f.apps[0].running = true;
    s.handle(OkLong, &f.ctx());
    assert!(
        s.pointer(Target::Grid(2), true, &f.ctx()).is_empty(),
        "blocked by overlay"
    );
    s.pointer(Target::Item(2), true, &f.ctx());
    assert!(s.overlay().is_none());
    s.handle(Quick, &f.ctx());
    s.pointer(Target::Outside, true, &f.ctx());
    assert!(s.overlay().is_none());
    // Settings rows.
    s.handle_ipc(ShellCommand::Settings);
    s.pointer(
        Target::SettingsCat(cat_index(Category::Customization)),
        true,
        &f.ctx(),
    );
    assert!(s.settings_rows_focus);
    // A click on the accent row only focuses it (no colour jump).
    let accent = settings::rows(Category::Customization, &f.ctx())
        .iter()
        .position(|r| r.id == RowId::Accent)
        .unwrap();
    assert_eq!(
        s.pointer(Target::SettingsRow(accent), true, &f.ctx()),
        vec![]
    );
    // On-screen keyboard keys.
    s.handle_ipc(ShellCommand::Search);
    s.pointer(Target::SearchKey(1, 0), true, &f.ctx());
    assert_eq!(s.search_osk.text(), "q");
}

/// The pointer passes over tabs and categories on the way to other things.
#[test]
fn what_turns_the_page_is_known_beforehand() {
    let f = Fixture::new();
    let mut s = Shell::new();
    // Home is open. The Control Center only opens with a click.
    let tabs: Vec<bool> = (0..TOP_ITEMS.len())
        .map(|i| s.turns_page(Target::Top(i)))
        .collect();
    assert_eq!(tabs, [false, true, true, true, true, false]);
    assert!(!s.turns_page(Target::Top(99)));
    assert!(!s.turns_page(Target::Rail(1)));

    s.pointer(Target::Top(3), true, &f.ctx());
    assert_eq!(s.page, Page::Store);
    assert!(!s.turns_page(Target::StoreCat(0)));
    assert!(s.turns_page(Target::StoreCat(2)));
    s.pointer(Target::StoreCat(2), false, &f.ctx());
    assert!(!s.turns_page(Target::StoreCat(2)));
    assert!(!s.turns_page(Target::StoreItem(1)));

    open_settings(&mut s, &f, Category::Display);
    assert!(!s.turns_page(Target::SettingsCat(cat_index(Category::Display))));
    assert!(s.turns_page(Target::SettingsCat(cat_index(Category::Sound))));
    assert!(!s.turns_page(Target::SettingsRow(1)));
}

fn place(name: &str) -> crate::files::Entry {
    crate::files::Entry {
        name: name.into(),
        path: format!("/{name}"),
        kind: crate::files::Kind::Folder,
        size: 0,
    }
}

#[test]
fn a_place_under_the_pointer_shows_its_files() {
    let f = Fixture::new();
    let mut s = Shell::new();
    let (files, _) = crate::files::Files::open(vec![place("Home"), place("USB")]);
    s.files = Some(files);
    assert!(!s.turns_page(Target::FilesPlace(0)));
    assert!(s.turns_page(Target::FilesPlace(1)));
    let list = Effect::Files(crate::files::FilesEffect::List("/USB".into()));
    assert_eq!(
        s.pointer(Target::FilesPlace(1), false, &f.ctx()),
        vec![list.clone()],
        "asked for at once, not with the next key"
    );
    assert!(s.pointer(Target::FilesPlace(1), false, &f.ctx()).is_empty());
    // A click on another one asks once as well.
    s.pointer(Target::FilesPlace(0), false, &f.ctx());
    let clicked = s.pointer(Target::FilesPlace(1), true, &f.ctx());
    assert_eq!(clicked.iter().filter(|e| **e == list).count(), 1);
}

#[test]
fn the_dialogs_of_files_take_the_pointer() {
    use crate::files::{Entry, FileOption, Files, FilesEffect, FilesMenu, Kind};
    let f = Fixture::new();
    let mut s = Shell::new();
    let (mut files, _) = Files::open(vec![place("Home")]);
    let film = |name: &str| Entry {
        name: name.into(),
        path: format!("/Home/{name}"),
        kind: Kind::Video,
        size: 1,
    };
    files.on_listed("/Home", Result::Ok(vec![film("a.mkv"), film("b.mkv")]));
    s.files = Some(files);
    let menu = |s: &Shell| s.files.as_ref().and_then(|f| f.menu.clone());
    let option = |s: &Shell, o: FileOption| {
        let all = s.files.as_ref().unwrap().options();
        Target::Item(all.iter().position(|x| *x == o).unwrap())
    };
    s.pointer(Target::Files(1), false, &f.ctx());
    s.handle(Action::Options, &f.ctx());

    // The selection follows, and what lies behind doesn't answer.
    let delete = option(&s, FileOption::Delete);
    assert!(s.pointer(delete, false, &f.ctx()).is_empty());
    assert!(matches!((menu(&s), delete), (Some(FilesMenu::Options(i)), Target::Item(k)) if i == k));
    assert!(s.pointer(Target::Files(0), true, &f.ctx()).is_empty());
    assert!(s.pointer(Target::Item(40), true, &f.ctx()).is_empty());
    assert!(matches!(menu(&s), Some(FilesMenu::Options(_))));

    // Delete, with its question.
    s.pointer(delete, true, &f.ctx());
    assert!(matches!(menu(&s), Some(FilesMenu::ConfirmDelete(1))));
    assert!(s.pointer(Target::Item(2), true, &f.ctx()).is_empty());
    let gone = Effect::Files(FilesEffect::Delete("/Home/b.mkv".into()));
    assert_eq!(s.pointer(Target::Item(0), true, &f.ctx()), vec![gone]);

    // A name, key by key.
    s.handle(Action::Options, &f.ctx());
    let rename = option(&s, FileOption::Rename);
    s.pointer(rename, true, &f.ctx());
    assert!(
        s.pointer(Target::OverlayKey(1, 0), false, &f.ctx())
            .is_empty()
    );
    s.pointer(Target::OverlayKey(1, 0), true, &f.ctx());
    let Some(FilesMenu::Edit(edit)) = menu(&s) else {
        panic!("still typing")
    };
    assert_eq!(edit.osk.focus(), (1, 0));
    assert_ne!(edit.osk.text(), "b.mkv", "the key was pressed");

    // Next to a dialog: back, and only as long as there is one.
    s.pointer(Target::Outside, true, &f.ctx());
    assert!(menu(&s).is_none() && s.files.is_some());
    assert!(s.pointer(Target::Outside, true, &f.ctx()).is_empty());
    assert!(s.files.is_some());
}

#[test]
fn catfyns_keyboard_and_its_menu_take_the_pointer() {
    use crate::fin::{Fin, FinEffect, Screen};
    use crate::jellyfin::{Account, Accounts};
    let mut f = Fixture::new();
    let mut s = Shell::new();
    let (fin, _) = Fin::open(&Accounts::default());
    s.fin = Some(fin);
    // Connect → its last row → an address by hand.
    let last = (0..9)
        .rev()
        .find(|i| {
            s.pointer(Target::Fin(0, *i), false, &f.ctx());
            matches!(s.fin.as_ref().unwrap().screen(), Some(Screen::Connect { index, .. }) if index == i)
        })
        .unwrap();
    for row in (0..=last).rev() {
        s.pointer(Target::Fin(0, row), true, &f.ctx());
        if matches!(
            s.fin.as_ref().unwrap().screen(),
            Some(Screen::Address { .. })
        ) {
            break;
        }
    }
    let typed = |s: &Shell| match s.fin.as_ref().unwrap().screen() {
        Some(Screen::Address { osk, .. }) => osk.text().to_string(),
        other => panic!("not the address: {other:?}"),
    };
    assert_eq!(typed(&s), "");
    s.pointer(Target::OverlayKey(1, 2), true, &f.ctx());
    assert_eq!(typed(&s).chars().count(), 1);

    // An account's menu.
    let account = |user: &str| Account {
        server: "http://tv:8096".into(),
        user_id: user.into(),
        token: "t".into(),
        ..Account::default()
    };
    f.media.accounts.add(account("one"));
    f.media.accounts.add(account("two"));
    let (mut fin, _) = Fin::open(&f.media.accounts);
    fin.on_home(Result::Ok(Default::default()));
    s.fin = Some(fin);
    s.handle(Action::Ok, &f.ctx());
    s.pointer(Target::Fin(0, 0), true, &f.ctx());
    let menu = |s: &Shell| match s.fin.as_ref().unwrap().screen() {
        Some(Screen::Settings { menu, .. }) => *menu,
        other => panic!("not the settings: {other:?}"),
    };
    assert_eq!(menu(&s), Some((0, 0)));
    assert!(s.pointer(Target::Fin(0, 1), true, &f.ctx()).is_empty());
    assert!(s.pointer(Target::Item(3), true, &f.ctx()).is_empty());
    s.pointer(Target::Item(2), false, &f.ctx());
    assert_eq!(menu(&s), Some((0, 2)));
    s.pointer(Target::Outside, true, &f.ctx());
    assert_eq!(menu(&s), None);
    s.pointer(Target::Fin(0, 0), true, &f.ctx());
    let hidden = Effect::Fin(FinEffect::SetIncognito(0, true));
    assert_eq!(s.pointer(Target::Item(1), true, &f.ctx()), vec![hidden]);
}

#[test]
fn a_season_under_the_pointer_shows_its_episodes() {
    use crate::fin::{Fin, FinEffect};
    let item = |id: &str, kind: &str| crate::jellyfin::Item {
        id: id.into(),
        kind_raw: kind.into(),
        name: id.into(),
        ..Default::default()
    };
    let f = Fixture::new();
    let mut s = Shell::new();
    let (mut fin, _) = Fin::open(&crate::jellyfin::Accounts::default());
    fin.open_series(item("show", "Series"));
    fin.on_seasons(
        "show",
        Result::Ok(vec![item("s1", "Season"), item("s2", "Season")]),
    );
    let episodes = vec![item("e1", "Episode"), item("e2", "Episode")];
    fin.on_episodes("s1", Result::Ok(episodes));
    s.fin = Some(fin);
    let load = |id: &str| {
        vec![Effect::Fin(FinEffect::LoadEpisodes {
            series: "show".into(),
            season: id.into(),
        })]
    };
    assert!(!s.turns_page(Target::Fin(0, 0)));
    assert!(!s.turns_page(Target::Fin(1, 1)), "an episode");
    assert!(s.turns_page(Target::Fin(0, 1)));
    assert_eq!(s.pointer(Target::Fin(0, 1), false, &f.ctx()), load("s2"));
    // Once, and a click on another season asks once as well.
    assert!(s.pointer(Target::Fin(0, 1), false, &f.ctx()).is_empty());
    assert_eq!(s.pointer(Target::Fin(0, 0), true, &f.ctx()), load("s1"));
    // Back on the season that is shown: its episodes stay.
    if let Some(fin) = s.fin.as_mut() {
        fin.on_episodes("s1", Result::Ok(vec![item("e1", "Episode")]));
    }
    assert!(s.pointer(Target::Fin(1, 0), false, &f.ctx()).is_empty());
    assert!(s.pointer(Target::Fin(0, 0), false, &f.ctx()).is_empty());
}

#[test]
fn escape_gesture_maps_to_leave_app() {
    let mut s = Shell::new();
    assert_eq!(s.handle_ipc(ShellCommand::Escape), vec![Effect::LeaveApp]);
}

#[test]
fn quick_settings_volume_row() {
    let f = Fixture::new();
    let mut s = Shell::new();
    s.handle_ipc(ShellCommand::Quick);
    // 6 tiles in 3 rows of 2; Down from the last row reaches the volume row.
    press(&mut s, &f, &[Down, Down, Down]);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { index }) if *index == QUICK_ITEMS.len()));
    assert_eq!(press(&mut s, &f, &[Left]), vec![Effect::VolumeStep(-1)]);
    assert_eq!(press(&mut s, &f, &[Right]), vec![Effect::VolumeStep(1)]);
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::ToggleMute]);
    press(&mut s, &f, &[Up]);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { index: 4 })));
}

#[test]
fn a_click_on_a_slider_sets_it() {
    let click = |f: &Fixture, page: Category, id: RowId, percent: u8| {
        let mut s = Shell::new();
        open_settings(&mut s, f, page);
        let rows = s.settings_rows(&f.ctx());
        let i = rows.iter().position(|r| r.id == id).unwrap();
        assert_eq!(s.settings_row, 0);
        // Another one was being changed with the arrows.
        s.settings_editing = Some((s.settings_cat, 0));
        let effects = s.pointer(Target::SettingsLevel(i, percent), true, &f.ctx());
        assert_eq!((s.settings_row, s.settings_editing), (i, None));
        effects
    };
    let mut f = Fixture::new();
    // From 40 %.
    let volume = |f: &Fixture, percent| click(f, Category::Sound, RowId::Volume, percent);
    for percent in [0, 35, 65, 100] {
        assert_eq!(volume(&f, percent), [Effect::SetVolume(percent)]);
    }
    assert_eq!(volume(&f, 40), []);
    // While it is muted a click brings the sound back, where it was as well.
    f.sys.volume.as_mut().unwrap().muted = true;
    assert_eq!(volume(&f, 40), [Effect::SetVolume(40)]);
    assert_eq!(volume(&f, 5), [Effect::SetVolume(5)]);
    f.sys.volume.as_mut().unwrap().percent = 0;
    assert_eq!(volume(&f, 0), []);
    f.sys.volume = None;
    assert_eq!(volume(&f, 65), []);
    // The picture shrinks by up to 10 %.
    let fit = |f: &Fixture, percent| click(f, Category::Display, RowId::PictureFit, percent);
    assert_eq!(fit(&f, 30), [Effect::SetSafeArea(3)]);
    assert_eq!(fit(&f, 95), [Effect::SetSafeArea(10)]);
    assert_eq!(fit(&f, 0), []);
    // The bar of a setup that is running only shows something.
    f.sys.appliance = true;
    f.sys.android.installed = true;
    f.sys.android_setup = Some(crate::android::SetupState {
        step: 2,
        total: 6,
        ..Default::default()
    });
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Android);
    let rows = s.settings_rows(&f.ctx());
    let i = rows.iter().position(|r| r.id == RowId::AndroidState);
    let i = i.unwrap();
    assert!(matches!(rows[i].kind, RowKind::Slider(_)));
    assert!(!can_be_set(&rows[i]));
    let e = s.pointer(Target::SettingsLevel(i, 90), true, &f.ctx());
    assert_eq!(e, []);
    // Along the bar the hand stays on the same thing.
    assert_eq!(Target::SettingsLevel(i, 90).whole(), Target::SettingsRow(i));
    assert_eq!(Target::SettingsRow(i).whole(), Target::SettingsRow(i));
}

#[test]
fn a_click_on_a_colour_takes_it() {
    let f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Customization);
    let rows = s.settings_rows(&f.ctx());
    let i = rows.iter().position(|r| r.id == RowId::Accent).unwrap();
    let teal = crate::prefs::accent_index("teal");
    // The hand only passes over it.
    let e = s.pointer(Target::SettingsColour(i, teal), false, &f.ctx());
    assert_eq!((s.settings_row, e), (i, vec![]));
    // Another one was being picked with the arrows.
    assert_eq!(press(&mut s, &f, &[Ok, Right]), []);
    assert!(s.settings_editing.is_some() && s.accent_pick.is_some());
    let e = s.pointer(Target::SettingsColour(i, teal), true, &f.ctx());
    assert_eq!(e, [Effect::SetAccent("teal".into())]);
    assert_eq!((s.settings_editing, s.accent_pick), (None, None));
    // The colour it has, one there isn't, and a row without colours.
    let now = crate::prefs::accent_index(&f.prefs.accent);
    let other = if i > 0 { i - 1 } else { i + 1 };
    for (row, colour) in [(i, now), (i, 99), (other, teal)] {
        let e = s.pointer(Target::SettingsColour(row, colour), true, &f.ctx());
        assert_eq!(e, [], "{row}, {colour}");
    }
    let row = Target::SettingsColour(i, teal).whole();
    assert_eq!(row, Target::SettingsRow(i));
}

#[test]
fn a_click_on_the_volume_in_quick_settings_sets_it() {
    let mut f = Fixture::new();
    for over_app in [false, true] {
        let mut s = Shell::new();
        s.quick_app = Some(QuickApp {
            name: "FreeTube".into(),
            mouse: Some(false),
            keyboard: true,
            larger: None,
            game: false,
        });
        s.open_quick(over_app);
        let row = s.quick_offset() + QUICK_ITEMS.len();
        let mut point = |target, click| {
            let effects = s.pointer(target, click, &f.ctx());
            let Some(Overlay::Quick { index }) = s.overlay() else {
                panic!("closed");
            };
            (*index, effects)
        };
        // From 40 %.
        for (percent, effects) in [
            (65, vec![Effect::SetVolume(65)]),
            (0, vec![Effect::SetVolume(0)]),
            (40, vec![]),
        ] {
            let level = Target::QuickLevel(row, percent);
            assert_eq!(point(level, true), (row, effects), "{percent}");
        }
        // Beside the bar it is OK, as with the keys.
        let mute = vec![Effect::ToggleMute];
        assert_eq!(point(Target::Item(row), true), (row, mute));
        // Along the bar the hand stays on the same thing.
        assert_eq!(Target::QuickLevel(row, 9).whole(), Target::Item(row));
        // A tile has no level.
        assert_eq!(point(Target::Item(row - 1), false), (row - 1, vec![]));
        assert_eq!(point(Target::QuickLevel(0, 65), true), (row - 1, vec![]));
    }
    // Another list has a row of that number, but no volume.
    let mut s = Shell::new();
    s.open_quick(false);
    s.overlays.push(Overlay::Power { index: 0 });
    let level = Target::QuickLevel(QUICK_ITEMS.len(), 65);
    assert_eq!(s.pointer(level, true, &f.ctx()), []);
    // The volume isn't known any more.
    s.overlays.pop();
    f.sys.volume = None;
    assert_eq!(s.pointer(level, true, &f.ctx()), []);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { index: 0 })));
}

#[test]
fn controller_settings_effects() {
    let mut f = Fixture::new();
    f.sys.controllers = vec!["8BitDo Pro 2".into()];
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Keys);
    // Pair → Key Mapper → the controller's layout → Use controllers.
    assert_eq!(
        press(&mut s, &f, &[Down, Down, Ok, Right]),
        vec![Effect::SetPadLayout {
            device: "8BitDo Pro 2".into(),
            nintendo: true
        }]
    );
    assert_eq!(
        press(&mut s, &f, &[Down, Ok]),
        vec![Effect::SetPadNav(false)]
    );
    // No controller: no controller rows and no "Use controllers" toggle.
    f.sys.controllers.clear();
    let rows = crate::settings::rows(Category::Keys, &f.ctx());
    assert!(
        rows.iter()
            .all(|r| !matches!(r.id, crate::settings::RowId::PadNav))
    );
}

#[test]
fn hdr_confirm_keeps_or_turns_off() {
    let f = Fixture::new();
    let mut s = Shell::new();
    s.confirm_hdr();
    // Revert is focused: a blind OK on a black screen turns HDR off.
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::SetHdr(false)]);
    assert!(s.overlay().is_none() && !s.hdr_pending);
    s.confirm_hdr();
    assert_eq!(press(&mut s, &f, &[Left, Ok]), vec![Effect::KeepHdr]);
    s.confirm_hdr();
    assert_eq!(s.on_display_timeout(), vec![Effect::SetHdr(false)]);
    assert!(s.overlay().is_none());
}

#[test]
fn quick_settings_over_an_app_return_to_it() {
    let f = Fixture::new();
    let mut s = Shell::new();
    s.quick_app = Some(QuickApp {
        name: "Catfyn".into(),
        mouse: None,
        keyboard: false,
        larger: None,
        game: false,
    });
    s.open_quick(true);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { index: 1 })));
    assert_eq!(s.quick_app_items(), vec![QuickAppItem::Close]);
    // Quick settings starts on its normal tiles, away from Close.
    press(&mut s, &f, &[Up]);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { index: 0 })));
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::AppWindow(crate::toplevel::WindowAction::Close)]
    );
    s.open_quick(true);
    assert_eq!(press(&mut s, &f, &[Back]), vec![Effect::ReturnToApp]);
    assert!(!s.quick_over_app);
    // An Android app may want to be written in.
    s.quick_app = Some(QuickApp {
        name: "Jellyfin".into(),
        mouse: None,
        keyboard: true,
        larger: None,
        game: false,
    });
    s.open_quick(true);
    assert_eq!(s.quick_offset(), 2);
    assert_eq!(
        press(&mut s, &f, &[Up, Ok]),
        vec![Effect::AppKeyboard, Effect::ReturnToApp]
    );
    // A Linux app also has Mouse. Up reaches that row; OK toggles it.
    s.quick_app = Some(QuickApp {
        name: "FreeTube".into(),
        mouse: Some(false),
        keyboard: true,
        larger: None,
        game: false,
    });
    s.open_quick(true);
    assert_eq!(s.quick_offset(), 3);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { index: 3 })));
    assert_eq!(
        press(&mut s, &f, &[Up, Ok]),
        vec![Effect::AppMouse(true), Effect::ReturnToApp]
    );
    s.quick_app.as_mut().unwrap().mouse = Some(true);
    s.open_quick(true);
    assert_eq!(
        press(&mut s, &f, &[Up, Ok]),
        vec![Effect::AppMouse(false), Effect::ReturnToApp]
    );
    s.open_quick(true);
    assert_eq!(
        press(&mut s, &f, &[Up, Right, Ok]),
        vec![Effect::AppKeyboard, Effect::ReturnToApp]
    );
    s.open_quick(true);
    assert_eq!(
        press(&mut s, &f, &[Up, Right, Right, Ok]),
        vec![Effect::AppWindow(crate::toplevel::WindowAction::Close)]
    );
    // A game's picture can be as large as the TV, or as it is.
    for on in [false, true] {
        s.quick_app.as_mut().unwrap().larger = Some(on);
        s.open_quick(true);
        assert_eq!(s.quick_offset(), 4);
        assert_eq!(
            press(&mut s, &f, &[Up, Right, Right, Ok]),
            vec![Effect::AppLarger(!on), Effect::ReturnToApp]
        );
    }
    // While it runs in Dolphin, a game can be ended and nothing be pointed at.
    let app = s.quick_app.as_mut().unwrap();
    (app.game, app.larger) = (true, None);
    let items = vec![QuickAppItem::EndGame, QuickAppItem::Close];
    assert_eq!(s.quick_app_items(), items);
    s.open_quick(true);
    assert_eq!(
        press(&mut s, &f, &[Up, Ok]),
        vec![Effect::AppEndGame, Effect::ReturnToApp]
    );
    // And Dolphin be closed: not only the game's window, which ends the game.
    s.open_quick(true);
    assert_eq!(
        press(&mut s, &f, &[Up, Right, Ok]),
        vec![Effect::AppCloseWithGame]
    );
    // Opened inside CatosTV: Back just closes it, the page stays.
    s.page = Page::Apps;
    s.open_quick(false);
    assert!(press(&mut s, &f, &[Back]).is_empty());
    assert_eq!(s.page, Page::Apps);
}

#[test]
fn kde_pairing_request_pops_up_once() {
    let mut f = Fixture::new();
    f.sys.kde = vec![crate::kdeconnect::KdeDevice {
        id: "abc".into(),
        name: "Pixel".into(),
        paired: false,
        reachable: true,
        pair_requested_by_peer: true,
    }];
    let mut s = Shell::new();
    s.on_kde_requests(&f.ctx());
    s.on_kde_requests(&f.ctx());
    assert_eq!(s.overlays.len(), 1);
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::KdeAccept("abc".into())]
    );
    s.kde_prompted.clear();
    s.on_kde_requests(&f.ctx());
    assert_eq!(
        press(&mut s, &f, &[Right, Ok]),
        vec![Effect::KdeReject("abc".into())]
    );
}

#[test]
fn catfyn_tile_home_row_and_input_routing() {
    let mut f = Fixture::new();
    f.apps[0].entry.command = crate::apps::FIN_COMMAND.into();
    let mut s = Shell::new();
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::OpenFin]);
    // The GUI opens it; input then goes to Catfyn, Back closes it.
    let (fin, _) = crate::fin::Fin::open(&f.media.accounts);
    s.fin = Some(fin);
    assert!(!s.text_mode(), "Connect is a list, not a keyboard");
    s.fin.as_mut().unwrap().on_discovered(vec![]);
    press(&mut s, &f, &[Back]);
    assert!(s.fin.is_none());
    // Continue watching on Home.
    let item = crate::jellyfin::Item {
        id: "m1".into(),
        kind_raw: "Movie".into(),
        ..Default::default()
    };
    f.media.home = vec![
        crate::fin::Row {
            title: "Continue watching".into(),
            items: vec![item.clone()],
            libraries: false,
        },
        crate::fin::Row {
            title: "Movies".into(),
            items: vec![item.clone(), item.clone()],
            libraries: false,
        },
    ];
    press(&mut s, &f, &[Down]);
    assert_eq!(s.home_media, Some((0, 0)));
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::FinPlayHome(item.clone())]
    );
    assert_eq!(
        press(&mut s, &f, &[Options]),
        vec![Effect::FinDetails(item.clone())]
    );
    press(&mut s, &f, &[Down, Right]);
    assert_eq!(s.home_media, Some((1, 1)));
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::FinDetails(item)]);
    press(&mut s, &f, &[Up, Up]);
    assert_eq!(s.home_media, None);
}

#[test]
fn settings_apps_search_filters_the_list() {
    let mut f = Fixture::new();
    // Ten apps: the search row appears.
    for i in 0..6 {
        let mut a = f.apps[0].clone();
        a.entry.name = format!("Zed {i}");
        a.entry.id = format!("zed{i}");
        f.apps.push(a);
    }
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Apps);
    let rows = s.settings_rows(&f.ctx());
    assert_eq!(rows[0].id, crate::settings::RowId::AppSearch);
    // (The fixture has no Flatpak, so no "Update store apps" row.) Below the
    // apps: what runs, and the hidden ones.
    assert_eq!(rows.len(), 1 + f.apps.len() + 2);
    press(&mut s, &f, &[Ok]);
    assert!(matches!(s.overlay(), Some(Overlay::AppsSearch { .. })));
    press(&mut s, &f, &[Char('z'), Char('e')]);
    let rows = s.settings_rows(&f.ctx());
    assert_eq!(
        rows.len(),
        1 + 6,
        "search row + the six Zed apps, no Update row"
    );
    assert_eq!(rows[0].title, "ze");
    press(&mut s, &f, &[Back]);
    assert!(s.overlay().is_none());
    assert_eq!(s.apps_filter, "ze");
}

#[test]
fn store_says_how_apps_work_with_the_remote() {
    assert_eq!(remote_fit("tv.kodi.Kodi"), Some("Works with the remote"));
    assert_eq!(
        remote_fit("io.freetubeapp.FreeTube"),
        Some("The remote works as a mouse")
    );
    assert_eq!(
        remote_fit("com.valvesoftware.Steam"),
        Some("Best with a game controller")
    );
    assert_eq!(remote_fit("org.example.Unknown"), None);
}

#[test]
fn store_downloads_log_and_installed_override() {
    let f = Fixture::new();
    let mut s = Shell::new();
    let item = StoreItem {
        id: "org.example.App".into(),
        name: "Example".into(),
        blurb: String::new(),
    };
    s.overlays.push(Overlay::StoreApp {
        item: item.clone(),
        index: 0,
    });
    let ctx = f.ctx();
    let eff = s.handle(Ok, &ctx);
    assert_eq!(eff, vec![Effect::StoreInstall("org.example.App".into())]);
    assert_eq!(s.store_log[0].state, StoreLogState::Installing);
    assert!(!s.store_installed(&ctx, "org.example.App"));
    // Finished: "Installed" at once, before the system list knows.
    s.on_store_done("org.example.App", Result::Ok(()));
    assert_eq!(s.store_log[0].state, StoreLogState::Installed);
    assert!(s.store_installed(&ctx, "org.example.App"));
    assert_eq!(
        s.actions_for(&item, &ctx),
        vec![StoreAction::Open, StoreAction::Remove]
    );
    // Downloads lists it.
    s.store_cat = STORE_CATS
        .iter()
        .position(|c| *c == StoreCat::Downloads)
        .unwrap();
    assert_eq!(s.store_items(&ctx), vec![item.clone()]);
    // Three system lists without it: the list decides again.
    for _ in 0..3 {
        s.settle_store_log(&ctx);
    }
    assert_eq!(s.store_log[0].state, StoreLogState::Done);
    assert!(!s.store_installed(&ctx, "org.example.App"));
    // A failure is recorded.
    s.on_store_job("org.example.App", Some(StoreJob::Installing(None)));
    s.on_store_done("org.example.App", Err("no space".into()));
    assert_eq!(
        s.store_log[0].state,
        StoreLogState::Failed("no space".into())
    );
}

#[test]
fn on_an_empty_recents_page_the_focus_is_to_be_seen() {
    let f = Fixture::new();
    let mut s = Shell::new();
    press(&mut s, &f, &[Up, Right, Ok]);
    assert_eq!(s.page, Page::Recents);
    s.clamp(&f.ctx());
    assert_eq!((s.top_focus, s.recents.on), (false, InRecents::Programs));
    press(&mut s, &f, &[Down, Left, Right]);
    assert_eq!(s.recents.on, InRecents::Programs);
    // The tabs are one step away.
    press(&mut s, &f, &[Up]);
    assert!(s.top_focus);
    press(&mut s, &f, &[Right]);
    assert_eq!(s.top_index, top_index_of(Page::Recents) + 1);
}

#[test]
fn debug_page_ssh_password_and_old_login() {
    use crate::debug::SshMode;
    // Settings → Debug.
    let mut f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Debug);
    assert_eq!(
        press(&mut s, &f, &[Ok, Down, Ok]),
        vec![Effect::DebugSsh(SshMode::UntilRestart)]
    );
    let ssh = |s: &Shell, f: &Fixture| s.settings_rows(&f.ctx()).remove(0);
    let row = ssh(&s, &f);
    assert!(row.busy);
    assert_eq!(row.value, "Until restart");
    assert_eq!(press(&mut s, &f, &[Ok]), vec![]);
    s.debug_ssh_busy = None;
    f.sys.debug.ssh_mode = SshMode::UntilRestart;
    assert!(!ssh(&s, &f).busy);
    assert_eq!(
        press(&mut s, &f, &[Ok, Down, Ok]),
        vec![Effect::DebugSsh(SshMode::Always)]
    );
    s.debug_ssh_busy = None;
    f.sys.debug.ssh_mode = SshMode::Always;
    assert_eq!(
        press(&mut s, &f, &[Ok, Up, Up, Ok]),
        vec![Effect::DebugSsh(SshMode::Off)]
    );
    s.debug_ssh_busy = None;
    // Change password: typed twice; a mismatch starts over.
    press(&mut s, &f, &[Down, Down, Ok]);
    assert!(matches!(s.overlay(), Some(Overlay::DebugPassword { .. })));
    let type_text = |s: &mut Shell, t: &str| {
        for c in t.chars() {
            press(s, &f, &[Char(c)]);
        }
    };
    type_text(&mut s, "abc");
    assert!(matches!(
        press(&mut s, &f, &[Ok]).as_slice(),
        [Effect::Toast(_)]
    ));
    type_text(&mut s, "d");
    assert_eq!(press(&mut s, &f, &[Ok]), vec![]);
    type_text(&mut s, "abce");
    assert!(matches!(
        press(&mut s, &f, &[Ok]).as_slice(),
        [Effect::Toast(_)]
    ));
    type_text(&mut s, "abcd");
    press(&mut s, &f, &[Ok]);
    type_text(&mut s, "abcd");
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::DebugPassword("abcd".into())]
    );
    assert!(s.overlay().is_none());
    // "Remove the old ok login" only once a catostv SSH login was seen.
    let ids = |f: &Fixture| {
        crate::settings::rows(Category::Debug, &f.ctx())
            .iter()
            .map(|r| r.id)
            .collect::<Vec<_>>()
    };
    f.sys.debug.old_login_present = true;
    assert!(!ids(&f).contains(&RowId::DebugRemoveOld));
    f.sys.debug.ssh_login_seen = true;
    assert!(ids(&f).contains(&RowId::DebugRemoveOld));
}

#[test]
fn quick_settings_network_ethernet_and_bluetooth() {
    // Network and Bluetooth open panels inside Quick settings.
    let mut f = Fixture::new();
    f.sys.wifi_on = Some(true);
    f.sys.ethernet = Some(crate::net::Ethernet {
        device: "eno1".into(),
        connection: Some("Wired connection 1".into()),
        connected: true,
        address: Some("192.168.1.88/24".into()),
        gateway: Some("192.168.1.1".into()),
        dns: vec!["192.168.1.44".into()],
        ..Default::default()
    });
    f.sys.bluetooth.available = true;
    f.sys.bluetooth.powered = true;
    f.sys.bt_devices = vec![crate::bluetooth::Device {
        address: "AA:BB:CC:DD:EE:01".into(),
        name: "Pad".into(),
    }];
    let mut s = Shell::new();
    press(&mut s, &f, &[Quick]);
    // Network tile (first) → panel, and a Wi-Fi scan starts.
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::ScanWifi]);
    assert!(matches!(s.overlay(), Some(Overlay::QuickNetwork { .. })));
    // Ethernet row → details with the current settings as the draft.
    press(&mut s, &f, &[Down, Ok]);
    assert!(matches!(s.overlay(), Some(Overlay::Ethernet { .. })));
    assert_eq!(s.eth_rows(), vec![EthRow::Method, EthRow::Save]);
    // Manual: the fields appear, prefilled from the current lease.
    press(&mut s, &f, &[Ok]);
    assert_eq!(s.eth_rows().len(), 5);
    assert_eq!(s.eth_draft.as_ref().unwrap().address, "192.168.1.88/24");
    // Edit the address: a bad value is refused, a good one kept.
    press(&mut s, &f, &[Down, Ok]);
    assert!(matches!(s.overlay(), Some(Overlay::EthField { .. })));
    for _ in 0..20 {
        press(&mut s, &f, &[Erase]);
    }
    let typed: Vec<Action> = "192.168.1.90".chars().map(Char).collect();
    press(&mut s, &f, &typed);
    assert_eq!(press(&mut s, &f, &[Ok]), vec![]);
    assert!(matches!(s.overlay(), Some(Overlay::Ethernet { .. })));
    assert_eq!(s.eth_draft.as_ref().unwrap().address, "192.168.1.90/24");
    // Save.
    let eff = press(&mut s, &f, &[Down, Down, Down, Ok]);
    assert!(matches!(
        &eff[0],
        Effect::SetEthernetIp { connection, config }
            if connection == "Wired connection 1" && config.manual && config.address == "192.168.1.90/24"
    ));
    // Back to the grid, then Bluetooth → panel → connect the paired pad.
    press(&mut s, &f, &[Back]);
    assert!(matches!(s.overlay(), Some(Overlay::Quick { .. })));
    press(&mut s, &f, &[Right, Ok]);
    assert!(matches!(s.overlay(), Some(Overlay::QuickBluetooth { .. })));
    assert_eq!(
        press(&mut s, &f, &[Down, Ok]),
        vec![Effect::BtConnect("AA:BB:CC:DD:EE:01".into())]
    );
}

#[test]
fn a_device_that_lost_its_pairing_is_paired_again() {
    // BlueZ dropped the pad's pairing but kept it: OK pairs it again
    // instead of a connect that can only fail.
    let mut f = Fixture::new();
    f.sys.bluetooth.available = true;
    f.sys.bluetooth.powered = true;
    f.sys.bt_devices = vec![crate::bluetooth::Device {
        address: "AA:BB:CC:DD:EE:01".into(),
        name: "Pad".into(),
    }];
    f.sys.bt_details.push(crate::bluetooth::DeviceInfo {
        address: "AA:BB:CC:DD:EE:01".into(),
        paired: false,
        ..Default::default()
    });
    let mut s = Shell::new();
    s.overlays.push(Overlay::QuickBluetooth { index: 1 });
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::BtPair("AA:BB:CC:DD:EE:01".into())]
    );
    assert_eq!(s.bt_busy.as_deref(), Some("AA:BB:CC:DD:EE:01"));
}

#[test]
fn accent_colour_slides_then_ok_picks() {
    // On the accent row OK starts choosing, Left/Right move a ring over the
    // swatches without changing anything, OK picks, Back forgets the ring.
    let f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Customization);
    let at = crate::settings::rows(Category::Customization, &f.ctx())
        .iter()
        .position(|r| r.id == RowId::Accent)
        .unwrap();
    s.settings_row = at;
    let original = f.ctx().prefs.accent.clone();
    assert_eq!(
        press(&mut s, &f, &[Right]),
        vec![],
        "arriving changes nothing"
    );
    assert!(s.accent_pick.is_none());
    assert_eq!(press(&mut s, &f, &[Ok, Right, Right]), vec![]);
    let two = crate::prefs::cycle_accent(&original, 2).to_string();
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::SetAccent(two)]);
    assert!(s.overlay().is_none());
    // OK and OK again with no ring moved changes nothing.
    assert_eq!(press(&mut s, &f, &[Ok, Ok]), vec![]);
    press(&mut s, &f, &[Ok]);
    press(&mut s, &f, &[Left]);
    assert!(s.accent_pick.is_some());
    press(&mut s, &f, &[Back]);
    assert!(s.accent_pick.is_none());
}

#[test]
fn updates_page_offers_the_found_version() {
    // Plan C: a check that found a version shows Install (its notes are
    // drawn as one box under the rows, not as rows).
    let mut f = Fixture::new();
    f.sys.updates.check = Some(Result::Ok(crate::updates::Check::Available(
        crate::updates::Manifest {
            version: "9.0.0".into(),
            notes: vec!["Faster Home".into()],
            ..Default::default()
        },
    )));
    let ids: Vec<RowId> = crate::settings::rows(Category::Updates, &f.ctx())
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(
        ids,
        [
            RowId::UpdateStatus,
            RowId::UpdateInstall,
            RowId::UpdateCheck
        ]
    );
    let mut s = Shell::new();
    // One comes here for that, so the page is entered there.
    open_settings(&mut s, &f, Category::Updates);
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::InstallUpdate]);
    // While installing, neither button is offered.
    f.sys.updates.install = Some(crate::updates::InstallState::Running(
        "fetch".into(),
        Some(7),
    ));
    let rows = crate::settings::rows(Category::Updates, &f.ctx());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].value, "Downloading the new version · 7%");
}

#[test]
fn a_new_version_waits_for_a_restart_and_the_old_one_stays_for_a_way_back() {
    use crate::updates::{Check, InstallState, Manifest, Versions};
    let mut f = Fixture::new();
    let found = Manifest {
        version: "9.0.0".into(),
        ..Default::default()
    };
    f.sys.updates.check = Some(Result::Ok(Check::Available(found)));
    let shown = |f: &Fixture| {
        let rows = crate::settings::rows(Category::Updates, &f.ctx());
        let ids: Vec<RowId> = rows.iter().map(|r| r.id).collect();
        (ids, rows[0].value.clone())
    };
    assert!(f.sys.updates.news().is_some());

    // Ready: nothing to install any more, but to restart.
    f.sys.updates.install = Some(InstallState::Ready("9.0.0".into()));
    f.sys.updates.versions.ready = Some("9.0.0".into());
    let (ids, status) = shown(&f);
    assert_eq!(
        ids,
        [
            RowId::UpdateStatus,
            RowId::UpdateRestart,
            RowId::UpdateCheck
        ]
    );
    assert_eq!(status, "Version 9.0.0 is ready");
    assert!(f.sys.updates.news().is_none());
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Updates);
    assert_eq!(press(&mut s, &f, &[Ok]), vec![]);
    assert!(matches!(s.overlay(), Some(Overlay::Power { index: 1 })));

    // One that didn't start can be tried again, but isn't news.
    f.sys.updates.install = None;
    f.sys.updates.versions = Versions {
        failed: Some("9.0.0".into()),
        ..Default::default()
    };
    let (ids, _) = shown(&f);
    assert_eq!(
        ids,
        [
            RowId::UpdateStatus,
            RowId::UpdateTrouble,
            RowId::UpdateInstall,
            RowId::UpdateCheck
        ]
    );
    assert!(f.sys.updates.news().is_none());

    // After going back, the newer one is on the disk: no second download.
    f.sys.updates.versions = Versions {
        other: Some("9.0.0".into()),
        ..Default::default()
    };
    let (ids, _) = shown(&f);
    assert_eq!(
        ids,
        [RowId::UpdateStatus, RowId::UpdateCheck, RowId::UpdateBack]
    );
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Updates);
    assert_eq!(press(&mut s, &f, &[Down, Down, Ok]), vec![]);
    // Cancel comes first.
    assert!(matches!(
        s.overlay(),
        Some(Overlay::BackConfirm { index: 0 })
    ));
    assert_eq!(press(&mut s, &f, &[Ok]), vec![]);
    assert!(s.overlay().is_none());
    assert_eq!(
        press(&mut s, &f, &[Ok, Right, Ok]),
        vec![Effect::ReturnToVersion]
    );

    // What went wrong is said with its number.
    f.sys.updates.install = Some(InstallState::Failed(
        "Not enough space on the disk: %1 GB are needed".into(),
        "3.4".into(),
    ));
    let rows = crate::settings::rows(Category::Updates, &f.ctx());
    assert_eq!(
        rows[1].subtitle,
        "Not enough space on the disk: 3.4 GB are needed"
    );
}

#[test]
fn a_release_of_another_edition_is_said_but_not_offered() {
    let mut f = Fixture::new();
    f.sys.updates.check = Some(Result::Ok(crate::updates::Check::Other(
        crate::updates::Manifest {
            version: "9.0.0".into(),
            ..Default::default()
        },
    )));
    let rows = crate::settings::rows(Category::Updates, &f.ctx());
    let ids: Vec<RowId> = rows.iter().map(|r| r.id).collect();
    assert_eq!(
        ids,
        [RowId::UpdateStatus, RowId::UpdateOther, RowId::UpdateCheck]
    );
    assert_eq!(rows[0].value, "No update for this edition");
    assert_eq!(rows[1].title, "CatosTV 9.0.0");
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Updates);
    assert_eq!(press(&mut s, &f, &[Down, Ok]), vec![]);
}

#[test]
fn android_try_again_keeps_the_store() {
    // E: after a failed setup, "Try again" starts the setup again with the
    // store chosen before, instead of asking for the store again.
    let mut f = Fixture::new();
    f.sys.android.installed = true;
    f.sys.android_setup = Some(crate::android::parse_setup_state(
        "step=2/5 Downloading\nresult=failed: Download failed\n",
    ));
    let ids: Vec<RowId> = crate::settings::rows(Category::Android, &f.ctx())
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, [RowId::AndroidState, RowId::AndroidRetry]);
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Android);
    assert_eq!(press(&mut s, &f, &[Down, Ok]), vec![Effect::AndroidSetup]);
    assert!(s.overlay().is_none(), "no store chooser");
}

#[test]
fn kde_connect_device_options() {
    // KDE Connect review: every device row opens its options.
    use crate::kdeconnect::KdeDevice;
    let dev = |paired, reachable, asked| KdeDevice {
        id: "abc".into(),
        name: "Pixel".into(),
        paired,
        reachable,
        pair_requested_by_peer: asked,
    };
    assert_eq!(
        kde_options(&dev(true, true, false)),
        [KdeOption::Ping, KdeOption::Unpair]
    );
    assert_eq!(kde_options(&dev(true, false, false)), [KdeOption::Unpair]);
    assert_eq!(kde_options(&dev(false, true, false)), [KdeOption::Pair]);
    assert_eq!(
        kde_options(&dev(false, true, true)),
        [KdeOption::Accept, KdeOption::Decline]
    );
    let mut f = Fixture::new();
    f.sys.kde = vec![dev(true, true, false)];
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Connect);
    let i = crate::settings::rows(Category::Connect, &f.ctx())
        .iter()
        .position(|r| r.id == RowId::KdeDevice(0))
        .unwrap();
    for _ in 0..i {
        press(&mut s, &f, &[Down]);
    }
    press(&mut s, &f, &[Ok]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::KdeDevice { device: 0, .. })
    ));
    assert_eq!(
        press(&mut s, &f, &[Down, Ok]),
        vec![Effect::KdeUnpair("abc".into())]
    );
}

#[test]
fn sleep_shows_the_screensaver_while_it_is_on() {
    let mut f = Fixture::new();
    let mut s = Shell::new();
    s.handle_ipc(ShellCommand::Power);
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::Screensaver]);
    f.prefs.screensaver = false;
    s.handle_ipc(ShellCommand::Power);
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::Power(PowerAction::Suspend)]
    );
}

#[test]
fn volume_panel_takes_the_keys() {
    let f = Fixture::new();
    let mut s = Shell::new();
    s.volume = Some(crate::volume_panel::VolumePanel::default());
    assert_eq!(press(&mut s, &f, &[Up]), vec![Effect::VolumeStep(1)]);
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::ToggleMute]);
    assert!(press(&mut s, &f, &[Back]).is_empty());
    assert!(s.volume.is_none());
    // Home closes it and goes Home as usual.
    s.volume = Some(crate::volume_panel::VolumePanel::default());
    s.handle(Action::Home, &f.ctx());
    assert!(s.volume.is_none());
}

/// The panel has the keys, but nobody who points at something else means it.
#[test]
fn a_press_beside_the_volume_panel_is_for_what_is_there() {
    use crate::volume_panel::{PanelPart as Part, VolumePanel};
    let mut f = Fixture::new();
    f.sys.volume = Some(crate::audio::VolumeState {
        percent: 40,
        muted: false,
    });
    f.sys.sinks = ["TV", "Speakers"]
        .into_iter()
        .zip(40..)
        .map(|(name, id)| crate::audio::Sink {
            id,
            name: name.into(),
            node_name: None,
            is_default: id == 40,
            kind: crate::audio::SinkKind::Other,
            through: None,
        })
        .collect();
    let mut s = Shell::new();
    s.volume = Some(VolumePanel::default());
    // The hand on its way there changes nothing yet.
    assert!(s.pointer(Target::Rail(1), false, &f.ctx()).is_empty());
    assert!(s.volume.is_some());
    let effects = s.pointer(Target::Rail(1), true, &f.ctx());
    assert_eq!(effects, [Effect::Launch(1)]);
    assert!(s.volume.is_none());
    // Nothing of a panel that has gone can be pressed.
    assert!(
        s.pointer(Target::Volume(Part::Mute), true, &f.ctx())
            .is_empty()
    );

    // The panel's own parts, each where it is.
    s.volume = Some(VolumePanel::default());
    let mut on = |part, click| {
        let effects = s.pointer(Target::Volume(part), click, &f.ctx());
        (effects, s.volume.clone().expect("open").outputs)
    };
    assert_eq!(on(Part::Mute, false), (vec![], None));
    assert_eq!(on(Part::Mute, true), (vec![Effect::ToggleMute], None));
    assert_eq!(
        on(Part::Level(65), true),
        (vec![Effect::SetVolume(65)], None)
    );
    assert_eq!(on(Part::Rest, true), (vec![], None));
    assert_eq!(on(Part::Output(1), true), (vec![], None));
    assert_eq!(on(Part::Outputs, true), (vec![], Some(0)));
    assert_eq!(on(Part::Output(1), false), (vec![], Some(1)));
    assert_eq!(on(Part::Output(7), true), (vec![], Some(1)));
    assert_eq!(on(Part::Output(1), true), (vec![Effect::SetSink(41)], None));
}

#[test]
fn screensaver_options_grey_out_while_it_is_off() {
    let mut f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Customization);
    s.settings_row = settings::rows(Category::Customization, &f.ctx())
        .iter()
        .position(|r| r.id == RowId::SaverPictures)
        .unwrap();
    let pictures_row = s.settings_row;
    assert_eq!(
        press(&mut s, &f, &[Ok, Right]),
        vec![Effect::SetSaverPictures("photos".into())]
    );
    f.prefs.screensaver = false;
    assert!(press(&mut s, &f, &[Right]).is_empty());
    assert!(press(&mut s, &f, &[Ok]).is_empty());
    // Still passed over to the next row.
    press(&mut s, &f, &[Down]);
    assert_eq!(s.settings_row, pictures_row + 1);
}

#[test]
fn settings_change_only_after_ok() {
    let f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Customization);
    let clock = crate::settings::rows(Category::Customization, &f.ctx())
        .iter()
        .position(|r| r.id == RowId::ClockFormat)
        .unwrap();
    s.settings_row = clock;
    // Left/Right on a row you only arrived at move, never change it.
    assert_eq!(press(&mut s, &f, &[Right]), vec![]);
    press(&mut s, &f, &[Left]);
    assert!(!s.settings_rows_focus);
    press(&mut s, &f, &[Right]);
    // OK starts, Back finishes without leaving the list.
    assert_eq!(press(&mut s, &f, &[Ok]), vec![]);
    assert!(s.settings_editing.is_some());
    assert_eq!(press(&mut s, &f, &[Right]), vec![Effect::SetClock24(false)]);
    press(&mut s, &f, &[Back]);
    assert!(s.settings_editing.is_none());
    assert!(s.settings_rows_focus);
    // A mouse click steps a choice straight on.
    assert_eq!(
        s.pointer(Target::SettingsRow(clock), true, &f.ctx()),
        vec![Effect::SetClock24(false)]
    );
    assert!(s.settings_editing.is_none());
}

#[test]
fn settings_focus_comes_back_to_a_row_that_was_missing_for_a_moment() {
    // Connecting headphones: one refresh lists no paired devices (Bluetooth
    // busy), the next lists them again. The focus goes back to the device,
    // not "Pair a new device" where the shorter list put it.
    let mut f = Fixture::new();
    f.sys.bluetooth.available = true;
    f.sys.bluetooth.powered = true;
    let device = |n: u8, name: &str| crate::bluetooth::Device {
        address: format!("AA:BB:CC:DD:EE:0{n}"),
        name: name.into(),
    };
    let paired = vec![device(1, "Speaker"), device(2, "Buds")];
    f.sys.bt_devices = paired.clone();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Bluetooth);
    press(&mut s, &f, &[Down, Down, Down]);
    assert_eq!(s.settings_row, 3, "on the buds");
    f.sys.bt_devices.clear();
    s.clamp(&f.ctx());
    assert_eq!(s.settings_row, 2, "the buds' row is gone for now");
    s.clamp(&f.ctx());
    f.sys.bt_devices = paired;
    s.clamp(&f.ctx());
    assert_eq!(s.settings_row, 3, "back on the buds");
    // Moving away yourself is not undone.
    press(&mut s, &f, &[Up]);
    s.clamp(&f.ctx());
    assert_eq!(s.settings_row, 2);
}

#[test]
fn power_menu_tiles_move_with_left_and_right() {
    let f = Fixture::new();
    let mut s = Shell::new();
    s.overlays.push(Overlay::Power { index: 0 });
    press(&mut s, &f, &[Left]);
    assert!(
        matches!(s.overlay(), Some(Overlay::Power { index: 0 })),
        "stops at Sleep"
    );
    press(&mut s, &f, &[Right, Right, Right]);
    assert!(
        matches!(s.overlay(), Some(Overlay::Power { index: 2 })),
        "stops at Power off"
    );
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::Power(PowerAction::PowerOff)]
    );
    // No Cancel tile: Back closes it.
    s.overlays.push(Overlay::Power { index: 1 });
    assert_eq!(press(&mut s, &f, &[Back]), vec![]);
    assert!(s.overlay().is_none());
}

fn vpn(name: &str, uuid: &str, on: bool) -> crate::vpn::Vpn {
    crate::vpn::Vpn {
        name: name.into(),
        uuid: uuid.into(),
        kind: crate::vpn::Kind::WireGuard,
        autoconnect: false,
        state: if on {
            crate::vpn::State::On
        } else {
            crate::vpn::State::Off
        },
    }
}

const VPN_A: &str = "1b4e28ba-2fa1-11d2-883f-0016d3cca427";
const VPN_B: &str = "2c5f39cb-3fa1-11d2-883f-0016d3cca428";

#[test]
fn vpns_on_the_network_page_one_at_a_time() {
    let mut f = Fixture::new();
    f.sys.vpns = vec![vpn("Home", VPN_A, true), vpn("Sweden", VPN_B, false)];
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Network);
    let rows = s.settings_rows(&f.ctx());
    let at = rows.iter().position(|r| r.id == RowId::Vpn(1)).unwrap();
    assert_eq!(
        rows[at - 2].value,
        "On: Home",
        "the heading says which is on"
    );
    s.settings_row = at;
    // Turning Sweden on turns Home off first.
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![
            Effect::VpnDown(VPN_A.into()),
            Effect::VpnUp {
                uuid: VPN_B.into(),
                name: "Sweden".into()
            }
        ]
    );
    // Busy until the answer: a second press does nothing.
    assert_eq!(press(&mut s, &f, &[Ok]), vec![]);
    assert_eq!(
        s.on_vpn_done(Result::Ok("VPN on: Sweden".into())),
        vec![Effect::Toast("VPN on: Sweden".into())]
    );
    // Holding OK: its options.
    press(&mut s, &f, &[OkLong]);
    assert!(matches!(
        s.overlay(),
        Some(Overlay::VpnOptions { vpn: 1, index: 0 })
    ));
    assert_eq!(
        press(&mut s, &f, &[Down, Ok]),
        vec![Effect::VpnAutoconnect(VPN_B.into(), true)]
    );
}

#[test]
fn adding_a_vpn_from_a_file() {
    let f = Fixture::new();
    let mut s = Shell::new();
    open_settings(&mut s, &f, Category::Network);
    let rows = s.settings_rows(&f.ctx());
    s.settings_row = rows.iter().position(|r| r.id == RowId::VpnAdd).unwrap();
    assert_eq!(press(&mut s, &f, &[Ok]), vec![Effect::VpnFindFiles]);
    assert!(matches!(s.overlay(), Some(Overlay::VpnAdd { .. })));
    assert_eq!(press(&mut s, &f, &[Ok]), vec![], "nothing found yet");
    s.on_vpn_files(vec![
        "/media/stick/se.conf".into(),
        "/media/stick/nl.ovpn".into(),
    ]);
    assert_eq!(
        press(&mut s, &f, &[Down, Ok]),
        vec![Effect::VpnImport("/media/stick/nl.ovpn".into())]
    );
    assert!(s.overlay().is_none());
}

#[test]
fn quick_settings_vpn_panel() {
    let mut f = Fixture::new();
    f.sys.vpns = vec![vpn("Home", VPN_A, false)];
    let mut s = Shell::new();
    s.overlays.push(Overlay::QuickVpn { index: 0 });
    assert_eq!(
        press(&mut s, &f, &[Ok]),
        vec![Effect::VpnUp {
            uuid: VPN_A.into(),
            name: "Home".into()
        }]
    );
    assert!(
        matches!(s.overlay(), Some(Overlay::QuickVpn { .. })),
        "stays open"
    );
    s.on_vpn_done(Result::Ok(String::new()));
    // Last row: Add a VPN.
    assert_eq!(press(&mut s, &f, &[Down, Ok]), vec![Effect::VpnFindFiles]);
    assert!(matches!(s.overlay(), Some(Overlay::VpnAdd { .. })));
}

#[test]
fn home_player_focus_returns_to_apps_and_recovers_when_playback_ends() {
    for theme in [prefs::Theme::Flat, prefs::Theme::Glassy] {
        let mut f = Fixture::new();
        f.prefs.theme = theme;
        f.media.now_playing = vec![crate::playback::NowPlaying {
            source: crate::playback::Source::CatTube,
            title: "Video".into(),
            paused: true,
            position: 30.0,
            duration: Some(120.0),
            artwork: Vec::new(),
        }];
        f.media.home = vec![crate::fin::Row {
            title: "Continue watching".into(),
            items: vec![crate::jellyfin::Item::default()],
            libraries: false,
        }];
        let mut s = Shell::new();
        s.rail_index = 2;
        press(&mut s, &f, &[Up]);
        assert!(s.home_now_playing && !s.top_focus);
        assert_eq!(
            press(&mut s, &f, &[Ok]),
            vec![Effect::ResumeNowPlaying(crate::playback::Source::CatTube)]
        );
        press(&mut s, &f, &[Down]);
        assert!(!s.home_now_playing);
        assert_eq!(s.rail_index, 2);
        press(&mut s, &f, &[Up, Up]);
        assert!(s.top_focus);
        press(&mut s, &f, &[Down]);
        assert!(s.home_now_playing && !s.top_focus);
        press(&mut s, &f, &[Back, Down]);
        assert_eq!(s.home_media, Some((0, 0)));
        assert!(!s.home_now_playing);
        assert!(
            s.pointer(
                Target::NowPlaying(crate::playback::Source::CatTube),
                true,
                &f.ctx()
            )
            .is_empty()
        );
        assert_eq!(s.home_media, Some((0, 0)));
        press(&mut s, &f, &[Up]);
        assert_eq!(
            s.pointer(
                Target::NowPlaying(crate::playback::Source::CatTube),
                true,
                &f.ctx()
            ),
            vec![Effect::ResumeNowPlaying(crate::playback::Source::CatTube)]
        );
        assert!(s.home_now_playing && !s.top_focus);
        f.media.now_playing.clear();
        s.clamp(&f.ctx());
        assert!(!s.home_now_playing);
        assert!(
            s.pointer(
                Target::NowPlaying(crate::playback::Source::CatTube),
                true,
                &f.ctx()
            )
            .is_empty()
        );
        s.pointer(Target::Rail(3), false, &f.ctx());
        assert_eq!(s.rail_index, 3);
        press(&mut s, &f, &[Up]);
        assert!(s.top_focus && !s.home_now_playing);
    }
}

#[test]
fn home_players_scroll_resume_by_source_and_keep_selection_when_list_changes() {
    use crate::playback::{NowPlaying, Source};
    for theme in [prefs::Theme::Flat, prefs::Theme::Glassy] {
        let mut f = Fixture::new();
        f.prefs.theme = theme;
        let player = |source| NowPlaying {
            source,
            title: "Same title".into(),
            paused: true,
            position: 12.5,
            duration: Some(120.0),
            artwork: Vec::new(),
        };
        f.media.now_playing = vec![
            player(Source::CatTube),
            player(Source::Catfyn),
            player(Source::Player),
        ];
        let mut s = Shell::new();
        press(&mut s, &f, &[Up, Right, Ok]);
        assert_eq!(s.home_player, Some(Source::Catfyn));
        assert_eq!(
            press(&mut s, &f, &[Ok]),
            vec![Effect::ResumeNowPlaying(Source::Catfyn)]
        );
        f.media.now_playing.swap(0, 1);
        s.clamp(&f.ctx());
        assert_eq!(s.home_player, Some(Source::Catfyn));
        f.media.now_playing.retain(|p| p.source != Source::CatTube);
        assert_eq!(
            press(&mut s, &f, &[Ok]),
            vec![Effect::ResumeNowPlaying(Source::Catfyn)]
        );
        assert_eq!(
            press(&mut s, &f, &[Right, Right, Ok]),
            vec![Effect::ResumeNowPlaying(Source::Player)]
        );
        press(&mut s, &f, &[Down]);
        assert_eq!(
            s.pointer(Target::NowPlaying(Source::Catfyn), true, &f.ctx()),
            vec![Effect::ResumeNowPlaying(Source::Catfyn)]
        );
        f.media.now_playing.retain(|p| p.source != Source::Catfyn);
        s.clamp(&f.ctx());
        assert_eq!(s.home_player, Some(Source::Player));
        assert!(s.home_now_playing);
        assert!(
            s.pointer(Target::NowPlaying(Source::Catfyn), true, &f.ctx())
                .is_empty()
        );
        assert_eq!(
            press(&mut s, &f, &[Left, Ok]),
            vec![Effect::ResumeNowPlaying(Source::Player)]
        );
        f.media.now_playing.clear();
        s.clamp(&f.ctx());
        assert_eq!(s.home_player, None);
        assert!(!s.home_now_playing);
    }
}

mod key_mapper_flow {
    use super::*;
    use crate::key_mapper::{Action as Mapped, key_name};

    fn supported() -> Vec<u16> {
        (0..=0x2ffu16).filter(|&c| key_name(c).is_some()).collect()
    }

    fn unsupported() -> u16 {
        (0..=0x2ffu16).find(|&c| key_name(c).is_none()).unwrap()
    }

    /// Settings → Navigation & controllers, focus on Key Mapper, OK.
    fn open(s: &mut Shell, f: &Fixture) -> Vec<Effect> {
        s.page = Page::Settings;
        s.settings_cat = Category::ALL
            .iter()
            .position(|&c| c == Category::Keys)
            .unwrap();
        s.settings_rows_focus = true;
        s.settings_row = s
            .settings_rows(&f.ctx())
            .iter()
            .position(|r| r.id == RowId::KeyMapper)
            .unwrap();
        press(s, f, &[Action::Ok])
    }

    fn mapper_step(s: &Shell) -> Option<&KeyStep> {
        match s.overlay() {
            Some(Overlay::KeyMapper(step)) => Some(step),
            _ => None,
        }
    }

    #[test]
    fn opens_on_ok_and_back_cancels_with_capture_off() {
        let f = Fixture::new();
        let mut s = Shell::new();
        assert_eq!(open(&mut s, &f), vec![Effect::KeyCapture(true)]);
        assert_eq!(
            mapper_step(&s),
            Some(&KeyStep::Capture { unsupported: false })
        );
        assert!(s.key_mapper_open());
        assert_eq!(
            press(&mut s, &f, &[Action::Back]),
            vec![Effect::KeyCapture(false)]
        );
        assert!(!s.key_mapper_open());
        assert_eq!(s.page, Page::Settings, "Back closes only the mapper");
        // OK is the Cancel button.
        open(&mut s, &f);
        assert_eq!(
            press(&mut s, &f, &[Action::Ok]),
            vec![Effect::KeyCapture(false)]
        );
        assert!(s.overlay().is_none());
    }

    #[test]
    fn unsupported_key_says_so_and_keeps_waiting() {
        let f = Fixture::new();
        let mut s = Shell::new();
        open(&mut s, &f);
        assert!(s.on_key_captured(unsupported(), &f.ctx()).is_empty());
        assert_eq!(
            mapper_step(&s),
            Some(&KeyStep::Capture { unsupported: true })
        );
    }

    #[test]
    fn new_key_picks_a_system_action_and_main_saves_it() {
        let f = Fixture::new();
        let mut s = Shell::new();
        let code = crate::cursor::KEY_CHANNELUP;
        open(&mut s, &f);
        assert_eq!(
            s.on_key_captured(code, &f.ctx()),
            vec![Effect::KeyCapture(false)]
        );
        assert_eq!(mapper_step(&s), Some(&KeyStep::Actions { code, index: 0 }));
        assert_eq!(
            s.overlay_len(s.overlay().unwrap(), &f.ctx()),
            2,
            "no Remove"
        );
        // A late press while the list shows is dropped.
        assert!(s.on_key_captured(code, &f.ctx()).is_empty());
        assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
        assert_eq!(mapper_step(&s), Some(&KeyStep::System { code, index: 0 }));
        assert!(press(&mut s, &f, &[Action::Back]).is_empty());
        assert_eq!(mapper_step(&s), Some(&KeyStep::Actions { code, index: 0 }));

        for (index, action) in [
            Mapped::BrightnessUp,
            Mapped::BrightnessDown,
            Mapped::VolumeUp,
            Mapped::VolumeDown,
            Mapped::Mute,
            Mapped::PowerMenu,
            Mapped::Home,
            Mapped::Quick,
            Mapped::Back,
        ]
        .into_iter()
        .enumerate()
        {
            assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
            press(&mut s, &f, &vec![Action::Down; index]);
            assert_eq!(
                press(&mut s, &f, &[Action::Ok]),
                vec![Effect::SaveKeyMapping(code, Some(action))]
            );
            assert!(!s.key_mapper_open());
            open(&mut s, &f);
            s.on_key_captured(code, &f.ctx());
        }
    }

    #[test]
    fn open_app_lists_visible_apps_and_stores_the_id() {
        let mut f = Fixture::new();
        f.prefs.hidden_apps = vec!["jellyfin".into()];
        f.apps[2].installed = false;
        let mut s = Shell::new();
        let code = supported()[0];
        open(&mut s, &f);
        s.on_key_captured(code, &f.ctx());
        press(&mut s, &f, &[Action::Down, Action::Ok]);
        assert_eq!(mapper_step(&s), Some(&KeyStep::Apps { code, index: 0 }));
        let names: Vec<&str> = key_mapper_apps(&f.ctx())
            .iter()
            .map(|a| a.entry.name.as_str())
            .collect();
        assert_eq!(names, ["YouTube", "Spotify", "Moonlight", "Firefox"]);
        // Back returns to the actions, on Open app.
        press(&mut s, &f, &[Action::Back]);
        assert_eq!(mapper_step(&s), Some(&KeyStep::Actions { code, index: 1 }));
        assert_eq!(
            press(&mut s, &f, &[Action::Ok, Action::Down, Action::Ok]),
            vec![Effect::SaveKeyMapping(
                code,
                Some(Mapped::App("spotify".into()))
            )]
        );
    }

    #[test]
    fn mapped_key_needs_three_presses_then_can_be_removed() {
        let mut f = Fixture::new();
        let (code, other) = (supported()[0], supported()[1]);
        f.prefs.key_map.insert(code, Mapped::Back);
        let mut s = Shell::new();
        open(&mut s, &f);
        // Its confirmation gets a fresh capture window.
        assert_eq!(
            s.on_key_captured(code, &f.ctx()),
            vec![Effect::KeyCapture(true)]
        );
        assert_eq!(mapper_step(&s), Some(&KeyStep::Confirm { code, left: 2 }));
        // Other keys are ignored.
        assert!(s.on_key_captured(other, &f.ctx()).is_empty());
        assert!(s.on_key_captured(unsupported(), &f.ctx()).is_empty());
        s.on_key_captured(code, &f.ctx());
        assert_eq!(mapper_step(&s), Some(&KeyStep::Confirm { code, left: 1 }));
        assert_eq!(
            s.on_key_captured(code, &f.ctx()),
            vec![Effect::KeyCapture(false)]
        );
        assert_eq!(mapper_step(&s), Some(&KeyStep::Actions { code, index: 0 }));
        assert_eq!(s.overlay_len(s.overlay().unwrap(), &f.ctx()), 3);
        assert!(press(&mut s, &f, &[Action::Ok]).is_empty());
        assert_eq!(
            mapper_step(&s),
            Some(&KeyStep::System {
                code,
                index: SYSTEM_KEY_ACTIONS.len() - 1
            })
        );
        assert!(
            press(&mut s, &f, &[Action::Ok]).is_empty(),
            "the same action again changes nothing"
        );
        open(&mut s, &f);
        for _ in 0..3 {
            s.on_key_captured(code, &f.ctx());
        }
        assert_eq!(
            press(&mut s, &f, &[Action::Down, Action::Down, Action::Ok]),
            vec![Effect::SaveKeyMapping(code, None)]
        );
    }

    #[test]
    fn timeout_home_and_panels_stop_capture() {
        let f = Fixture::new();
        let mut s = Shell::new();
        open(&mut s, &f);
        assert_eq!(
            s.on_key_capture_timeout(),
            vec![
                Effect::Toast("No key pressed".into()),
                Effect::KeyCapture(false)
            ]
        );
        assert!(!s.key_mapper_open());
        // A stale timeout does nothing.
        assert!(s.on_key_capture_timeout().is_empty());
        open(&mut s, &f);
        assert_eq!(
            press(&mut s, &f, &[Action::Home]),
            vec![Effect::KeyCapture(false)]
        );
        assert!(!s.key_mapper_open());
        // Quick settings over it: capture off, and on again after.
        open(&mut s, &f);
        assert_eq!(
            press(&mut s, &f, &[Action::Quick]),
            vec![Effect::KeyCapture(false)]
        );
        assert!(s.key_mapper_open(), "still open under the panel");
        assert_eq!(
            press(&mut s, &f, &[Action::Back]),
            vec![Effect::KeyCapture(true)]
        );
        assert_eq!(
            s.handle_ipc(ShellCommand::Settings),
            vec![Effect::KeyCapture(false)]
        );
    }
}
