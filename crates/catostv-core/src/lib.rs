//! # catostv-core
//!
//! Display-independent logic for CatosTV. **Standard library only**, this
//! crate must build and test with no network access and no GUI stack, so
//! the parts of CatosTV most likely to hurt someone (disk selection, install
//! plan, process control) are always verifiable.
//!
//! Module map:
//!
//! | Area            | Modules                                              |
//! |-----------------|------------------------------------------------------|
//! | Foundations     | `error`, `process` (timeouts, no shell), `env`       |
//! | UI support      | `prefs` (accent, first run), `fonts` (TTC faces)     |
//! | Remote input    | `input` (keys → actions, long press), `osk`,         |
//! |                 | `key_mapper` (spare keys → actions, labwc block)     |
//! | Escape gesture  | `gesture` (repeat/hold Back), `evdev` (devices)      |
//! | Shell UX        | `shell` (navigation state machine), `settings`       |
//! | Installer UX    | `installer` (wizard state machine), `timezone`,      |
//! |                 | `keyboard` (XKB layouts)                             |
//! | Installer core  | `disk` (target safety), `install` (plan + executor)  |
//! | Apps            | `apps` (registry model), `lifecycle` (processes)     |
//! | App sources     | `desktop` (Flatpak/Waydroid discovery), `flatpak`,   |
//! |                 | `icon_theme` (Papirus icons)                         |
//! |                 | (Flathub store), `android` (Waydroid, USB APKs)      |
//! | System adapters | `net`, `bluetooth`, `audio`, `power`, `compositor`,  |
//! |                 | `sysinfo` (free storage)                             |
//! | Compositor      | `wayland` (wire client), `toplevel` (windows),       |
//! |                 | `wlpointer` (moves the pointer), `overlay` (pictures  |
//! |                 | over the apps), `outputs`, `fdpass`, `idle` (input   |
//! |                 | after a quiet while)                                 |
//! | Windows         | `windows` (the compositor's list), `x11` (what        |
//! |                 | Xwayland knows), `desk` (whose each one is, and how   |
//! |                 | large), `zoom`, `heads` (old games as large as the    |
//! |                 | TV)                                                  |
//! | Devices         | `display` (wlr-randr), `cec` (HDMI-CEC → keys)       |
//! | IPC             | `ipc` (compositor shortcuts → shell), `hands` (Wii   |
//! |                 | Remotes → overlay)                                   |
//! | LAN daemons     | `http`, `ssdp`, `signal` (castd / remoted plumbing)  |
//! | Casting         | `dlna` (MediaRenderer), `mpv` (player), `dial` (YouTube) |
//! | Phone remote    | `remote` (web remote), `kdeconnect` (KDE Connect)    |
//! | Wii Remote      | `wiimote` (buttons, pointer, profiles, engine)       |
//! | Streaming       | `providers` (services, test records, websites)       |

pub mod env;
pub mod error;
pub mod fonts;
pub mod process;

pub mod input;
pub mod key_mapper;
pub mod osk;

pub mod backdrop;
pub mod cursor;
pub mod evdev;
pub mod fdpass;
pub mod gamepad;
pub mod gesture;
pub mod gpu;
pub mod gpu_memory;

pub mod installer;
pub mod keyboard;
pub mod prefs;
pub mod settings;
pub mod shell;
pub mod timezone;

pub mod disk;
pub mod install;

pub mod apps;
pub mod lifecycle;
pub mod providers;

pub mod android;
pub mod android_hand;
pub mod app_keyboard;
pub mod catos_apps;
pub mod cattube;
pub mod debug;
pub mod desk;
pub mod desktop;
pub mod files;
pub mod fin;
pub mod first_party;
pub mod flatpak;
pub mod icon_theme;
pub mod jellyfin;
pub mod permissions;
pub mod playback;
pub mod plex;
pub mod steam;
pub mod sysinfo;

pub mod audio;
pub mod bluetooth;
pub mod brightness;
pub mod cec;
pub mod compositor;
pub mod display;
pub mod heads;
pub mod idle;
pub mod net;
pub mod opening;
pub mod outputs;
pub mod overlay;
pub mod own_picture;
pub mod power;
pub mod programs;
pub mod running;
pub mod toplevel;
pub mod touch;
pub mod typing;
pub mod uinput;
pub mod updates;
pub mod upnext;
pub mod usage;
pub mod wayland;
pub mod wiimote;
pub mod windows;
pub mod wlfilter;
pub mod wlpointer;
pub mod x11;
pub mod zoom;

pub mod hands;
pub mod ipc;

pub mod http;
pub mod signal;
pub mod ssdp;
pub mod wait;

pub mod dial;
pub mod dlna;
pub mod mpv;

pub mod kdeconnect;
pub mod remote;
pub mod screensaver;
pub mod versions;
pub mod volume_panel;
pub mod vpn;

pub use error::{Error, Result};

#[cfg(test)]
mod testutil;

#[cfg(test)]
mod repo_consistency {
    //! Cross-file checks that keep config files and code in sync.

    fn repo_file(rel: &str) -> String {
        std::fs::read_to_string(format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR")))
            .unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    /// Minimal reader for the simple `[[app]]` / `key = "value"` subset used
    /// by apps.toml (the real parser lives in the GUI crate).
    fn read_apps_toml(text: &str) -> Vec<crate::apps::AppSpec> {
        let mut apps: Vec<crate::apps::AppSpec> = Vec::new();
        for line in text.lines().map(str::trim) {
            if line == "[[app]]" {
                apps.push(Default::default());
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            if line.starts_with('#') {
                continue;
            }
            let v = v.trim().trim_matches('"').to_string();
            let Some(a) = apps.last_mut() else { continue };
            match k.trim() {
                "name" => a.name = v,
                "subtitle" => a.subtitle = Some(v),
                "icon" => a.icon = Some(v),
                "accent" => a.accent = Some(v),
                "command" => a.command = v,
                _ => {}
            }
        }
        apps
    }

    #[test]
    fn shipped_apps_toml_matches_builtin_defaults() {
        let shipped = read_apps_toml(&repo_file(
            "target-root/home/catostv/.config/catostv/apps.toml",
        ));
        assert_eq!(shipped, crate::apps::default_specs());
    }

    #[test]
    fn firefox_profiles_referenced_by_apps_exist() {
        let mut argvs: Vec<Vec<String>> = crate::apps::defaults()
            .into_iter()
            .map(|a| a.argv().unwrap())
            .collect();
        argvs.push(crate::dial::youtube_command().unwrap());
        let mut checked = 0;
        for argv in argvs {
            if let Some(i) = argv.iter().position(|a| a == "--profile") {
                let home = std::env::var("HOME").unwrap_or_else(|_| "/home/catostv".into());
                let rel = argv[i + 1].replacen(&home, "home/catostv", 1);
                repo_file(&format!("target-root/{rel}/user.js"));
                checked += 1;
            }
        }
        assert!(checked >= 1, "the YouTube cast profile is checked");
    }

    #[test]
    fn session_scripts_do_not_use_private_dbus() {
        for f in [
            "target-root/usr/local/bin/catostv-session",
            "iso-overlay/usr-local-bin-catostv-live-session",
        ] {
            let text = repo_file(f);
            assert!(
                !text
                    .lines()
                    .any(|l| !l.trim_start().starts_with('#') && l.contains("dbus-run-session")),
                "{f} must use the systemd user bus"
            );
        }
    }

    #[test]
    fn greetd_never_falls_back_to_a_login_prompt() {
        for f in [
            "target-root/etc/greetd/config.toml",
            "iso-overlay/etc/greetd/config.toml",
        ] {
            let text = repo_file(f);
            assert!(!text.contains("agreety --cmd"), "{f}");
        }
    }

    #[test]
    fn every_installed_binary_is_built_into_the_iso() {
        let script = repo_file("scripts/build-iso.sh");
        let line = script
            .lines()
            .find(|l| l.starts_with("BINARIES=("))
            .expect("BINARIES= line in build-iso.sh");
        for b in crate::install::INSTALLED_BINARIES {
            assert!(line.contains(b), "build-iso.sh BINARIES lacks {b}");
        }
        // Their modes come from the same list (mkarchiso drops modes).
        assert!(
            script
                .contains(r#"for b in "${BINARIES[@]}" catostv-live-session catostv-live-gpu; do"#)
        );
        assert!(script.contains(r#"[\"/usr/local/bin/$b\"]=\"0:0:755\""#));
    }

    #[test]
    fn deploy_and_update_scripts_take_every_installed_binary() {
        for script in ["deploy.sh", "make-update.sh"] {
            let text = repo_file(&format!("scripts/{script}"));
            let line = text
                .lines()
                .find(|l| l.starts_with("BINS=("))
                .unwrap_or_else(|| panic!("BINS= line in {script}"));
            let listed: Vec<&str> = line
                .trim_start_matches("BINS=(")
                .trim_end_matches(')')
                .split_whitespace()
                .collect();
            assert_eq!(listed, crate::install::INSTALLED_BINARIES, "{script}");
        }
    }

    #[test]
    fn cattube_staging_helper_is_shipped_and_executable() {
        use std::os::unix::fs::PermissionsExt;

        let helper = format!(
            "{}/../../scripts/fetch-cattube.sh",
            env!("CARGO_MANIFEST_DIR")
        );
        let metadata = std::fs::metadata(&helper)
            .expect("the CatTube staging helper must be included with the build scripts");
        assert!(metadata.is_file());
        assert_ne!(metadata.permissions().mode() & 0o111, 0);
        assert!(!repo_file("cattube.lock").is_empty());
        for script in ["lay-out-root.sh", "deploy.sh"] {
            assert!(repo_file(&format!("scripts/{script}")).contains("scripts/fetch-cattube.sh"));
        }
        assert!(
            std::path::Path::new(&format!(
                "{}/../../scripts/configure-live-initramfs.py",
                env!("CARGO_MANIFEST_DIR")
            ))
            .is_file()
        );
        assert!(repo_file("scripts/build-iso.sh").contains("scripts/configure-live-initramfs.py"));
    }

    #[test]
    fn the_hands_helper_for_android_is_built_and_found() {
        for script in ["lay-out-root.sh", "deploy.sh"] {
            let script = repo_file(&format!("scripts/{script}"));
            assert!(script.contains("scripts/build-android-hand.sh"));
        }
        let share = "/usr/local/share/catostv";
        let build = repo_file("scripts/build-android-hand.sh");
        assert!(build.contains(&format!("{share}/android-hand.jar")));
        let program = repo_file("target-root/usr/local/lib/catostv/android-hand");
        let inside = repo_file(&format!("target-root{share}/android-hand.sh"));
        assert!(program.contains(&format!("\nSHARE={share}\n")));
        // Root doesn't write into Android's files from outside: a link laid
        // there could lead it anywhere.
        let names = "'s/^android-/catostv-/' -cf - android-hand.jar android-hand.sh";
        assert!(program.contains(&format!("tar -C \"$SHARE\" --transform {names} ")));
        assert!(!program.contains("/root$TMP"));
        for script in [&program, &inside] {
            assert!(script.contains("\nTMP=/data/local/tmp\n"));
        }
        assert!(program.trim_end().ends_with("\"$TMP/catostv-hand.sh\""));
        assert!(repo_file("android/hand/Hand.java").contains("package catostv;"));
        // Android switches its keyboard on again at the end of any app, so the
        // helper keeps it off with the same command as the script.
        let java =
            "CLASSPATH=$TMP/catostv-hand.jar app_process /system/bin catostv.Hand \"$OFF\"\n";
        assert!(inside.contains("\neval \"$OFF\"\n") && inside.contains(java));
        // Its output is the line to catostv-inputd: the helper alone speaks.
        for line in inside.lines().filter(|l| !l.starts_with('#')) {
            let speaks = ["ime disable", "ime enable", "ime set"];
            if speaks.iter().any(|s| line.contains(s)) {
                let line = line.trim_end_matches('\'');
                assert!(line.ends_with(">/dev/null"), "{line}");
            }
        }
        // Connecting starts it, and nothing has to be switched on for that.
        let units = "target-root/etc/systemd/system";
        let socket = repo_file(&format!("{units}/catostv-android-hand.socket"));
        let at = format!("ListenStream={}\n", crate::android_hand::SOCKET);
        assert!(socket.contains(&at) && socket.contains("SocketUser=catostv\nSocketMode=0600"));
        let service = repo_file(&format!("{units}/catostv-android-hand@.service"));
        assert!(service.contains("/usr/local/lib/catostv/android-hand\n"));
        let wants = repo_file(&format!(
            "{units}/waydroid-container.service.d/catostv-hand.conf"
        ));
        assert!(wants.contains("Wants=catostv-android-hand.socket"));
    }

    #[test]
    fn lending_wii_remotes_is_a_helper_of_its_own() {
        let units = "target-root/etc/systemd/system";
        let socket = repo_file(&format!("{units}/catostv-wii-lend.socket"));
        let at = format!("ListenStream={}\n", crate::wiimote::lend::SOCKET);
        assert!(socket.contains(&at) && socket.contains("SocketUser=catostv\nSocketMode=0600"));
        let service = repo_file(&format!("{units}/catostv-wii-lend@.service"));
        let program = "usr/local/lib/catostv/wii-lend";
        assert!(service.contains(&format!("ExecStart=/{program}\n")));
        // It may load a driver and nothing else, and reaches nobody.
        for line in [
            "CapabilityBoundingSet=CAP_SYS_MODULE",
            "NoNewPrivileges=yes",
            "ProtectSystem=strict",
            "ProtectHome=yes",
            "PrivateNetwork=yes",
        ] {
            assert!(service.contains(&format!("\n{line}\n")), "{line}");
        }
        let setup = repo_file("target-root/usr/local/lib/catostv/post-install");
        assert!(setup.contains(" catostv-wii-lend.socket "));
        let test = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/wii-lend.py");
        let out = std::process::Command::new("python3")
            .args(["-I", "-B", test])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");
    }

    #[test]
    fn dolphin_starts_set_up_and_takes_over_from_the_one_of_the_store() {
        let test = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/dolphin.py");
        let out = std::process::Command::new("python3")
            .args(["-I", "-B", test])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");
        // The controller it sets up is the one a Wii Remote makes.
        let starter = repo_file("target-root/usr/local/bin/catostv-dolphin");
        let pad = format!("evdev/{{n}}/{}\"", crate::cursor::WII_PAD_NAME);
        assert!(starter.contains(&pad));
    }

    #[test]
    fn a_release_says_which_edition_it_is() {
        // Without this line a release of the original, or of a fork of this
        // one, could replace what is on a TV.
        let conf = repo_file("target-root/etc/catostv/updates.conf");
        assert_eq!(crate::updates::parse_edition(&conf), "wii");
        let url = crate::updates::parse_config(&conf).unwrap();
        assert!(url.starts_with("https://api.github.com/repos/") && url.contains("/releases"));
        assert!(repo_file("scripts/make-update.sh").contains("\"edition\": edition"));
    }

    #[test]
    fn the_iso_and_the_update_bring_the_same_files() {
        // One script lays them out, and says last what it laid out.
        for script in ["build-iso.sh", "make-update.sh"] {
            let script = repo_file(&format!("scripts/{script}"));
            assert!(script.contains("scripts/lay-out-root.sh"));
            assert!(!script.contains("git ls-files -z target-root"));
        }
        let script = repo_file("scripts/lay-out-root.sh");
        let at = |what: &str| {
            script
                .find(what)
                .unwrap_or_else(|| panic!("no {what} in lay-out-root.sh"))
        };
        let list = at("> \"$SHARE/files.txt\"");
        for made in [
            "fetch-cattube.sh \"$DIR\"",
            "build-android-hand.sh \"$DIR\"",
            "> \"$SHARE/packages.txt\"",
            "> \"$SHARE/build\"",
        ] {
            assert!(at(made) < list, "{made}");
        }
        // The workflow signs, and a TV trusts the key that comes with it.
        let workflow = repo_file(".github/workflows/iso.yml");
        assert!(workflow.contains("./scripts/make-update.sh out "));
        let key = crate::updates::KEYRING;
        for text in [&workflow, &repo_file("scripts/new-release-key.sh")] {
            assert!(text.contains(&format!("target-root{key}")));
        }
        let finder = repo_file("target-root/usr/local/lib/catostv/update");
        assert!(finder.contains(&format!("\"{key}\"")));
    }

    #[test]
    fn session_daemons_are_supervised() {
        let autostart = repo_file("target-root/home/catostv/.config/labwc/autostart");
        for b in [
            "catostv-shell",
            "catostv-overlay",
            "catostv-inputd",
            "catostv-cecd",
            "catostv-castd",
            "catostv-remoted",
            "catostv-wlfilter",
        ] {
            assert!(
                autostart
                    .lines()
                    .any(|l| l.trim_start().starts_with("supervise ")
                        && l.contains(&format!("/usr/local/bin/{b}"))),
                "autostart does not supervise {b}"
            );
        }
    }

    #[test]
    fn screen_off_always_has_its_wake_net() {
        // The shell only switches the screen off when both tools exist, and
        // swayidle is what turns it back on at the first input.
        for t in crate::display::POWER_TOOLS {
            assert!(
                crate::install::BASE_PACKAGES.contains(&t),
                "{t} is not installed"
            );
        }
        let autostart = repo_file("target-root/home/catostv/.config/labwc/autostart");
        let line = autostart
            .lines()
            .find(|l| l.trim_start().starts_with("supervise swayidle "))
            .expect("autostart supervises swayidle");
        assert!(line.contains("wlopm --on"), "{line}");
    }

    #[test]
    fn home_key_is_global_in_the_installed_session() {
        let rc = repo_file("target-root/home/catostv/.config/labwc/rc.xml");
        for key in ["XF86HomePage", "W-Home", "Home"] {
            let start = rc
                .find(&format!("key=\"{key}\""))
                .unwrap_or_else(|| panic!("rc.xml lacks {key}"));
            let block = &rc[start..start + rc[start..].find("</keybind>").unwrap()];
            assert!(block.contains("catostv-ctl home"), "{key}: {block}");
        }
    }

    #[test]
    fn no_plain_f11_binding() {
        // The shell's chords end in F11/F12/F9/F10; plain F11 toggled full
        // screen when a chord's modifiers got lost.
        for f in [
            "target-root/home/catostv/.config/labwc/rc.xml",
            "iso-overlay/root/.config/labwc/rc.xml",
        ] {
            assert!(!repo_file(f).contains("<keybind key=\"F11\">"), "{f}");
        }
    }

    #[test]
    fn window_rules_never_toggle_fullscreen() {
        for f in [
            "target-root/home/catostv/.config/labwc/rc.xml",
            "iso-overlay/root/.config/labwc/rc.xml",
        ] {
            // Window rules only (the green window button toggles full
            // screen on purpose; a rule must never).
            let text = repo_file(f);
            let rules = text
                .split("<windowRules>")
                .nth(1)
                .and_then(|r| r.split("</windowRules>").next())
                .unwrap_or("");
            assert!(!rules.contains("name=\"ToggleFullscreen\""), "{f}");
        }
    }
}

pub mod hidden_apps;
