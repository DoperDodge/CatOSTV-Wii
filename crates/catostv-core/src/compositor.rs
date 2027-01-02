//! Switching labwc workspaces from the shell.
//!
//! labwc has no command IPC, but it does honour key bindings coming from
//! virtual keyboards (matched by keysym). CatosTV therefore reserves two key
//! chords that no remote produces and binds them in the installed
//! `rc.xml`:
//!
//! | Chord        | labwc action        | Used for                          |
//! |--------------|---------------------|-----------------------------------|
//! | `W-A-F11`    | GoToDesktop 1       | return to CatosTV after an app exits |
//! | `W-A-F12`    | GoToDesktop 2       | resume a running app              |
//! | `W-A-F9`     | shell window onto desktop 2, on top | Quick settings or the volume panel over an app |
//! | `W-A-F10`    | shell window back to desktop 1 | that closed again           |
//!
//! The shell "presses" them with `wtype`. A unit test checks that rc.xml
//! still contains the bindings.
//!
//! Status: designed against labwc's keyboard.c (virtual keyboards fall back
//! to keysym matching). Runtime-UNVERIFIED until tested on an appliance.

use crate::error::{Error, Result};
use crate::process::{Cmd, Runner};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) static CONFIG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub const SHOW_SHELL_KEYBIND: &str = "W-A-F11";
pub const SHOW_APP_KEYBIND: &str = "W-A-F12";
pub const OVER_APP_KEYBIND: &str = "W-A-F9";
pub const LEAVE_APP_KEYBIND: &str = "W-A-F10";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AndroidRecovery {
    Shell,
    App,
}

/// Android may open a window on its own, even while the shell still draws.
pub fn android_recovery(
    android_activated: bool,
    shell_expected: bool,
    android_expected: bool,
) -> Option<AndroidRecovery> {
    if !android_activated {
        None
    } else if shell_expected {
        Some(AndroidRecovery::Shell)
    } else if !android_expected {
        Some(AndroidRecovery::App)
    } else {
        None
    }
}

fn chord(key: &str) -> Cmd {
    Cmd::new("wtype").args([
        "-M", "logo", "-M", "alt", "-k", key, "-m", "alt", "-m", "logo",
    ])
}

fn press(r: &mut dyn Runner, key: &str, appliance: bool) -> Result<()> {
    if !appliance {
        return Err(Error::msg(
            "Switching to the app needs the CatosTV appliance session",
        ));
    }
    // One chord at a time: two overlapping ones (an app's window going while
    // the next one opens) can let a key through without its modifiers.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    r.run_ok(&chord(key))?;
    Ok(())
}

/// Show the App workspace (resume the running app).
pub fn show_app_workspace(r: &mut dyn Runner, appliance: bool) -> Result<()> {
    press(r, "F12", appliance)
}

/// Show the CatosTV workspace (e.g. after the foreground app exited).
pub fn show_shell_workspace(r: &mut dyn Runner, appliance: bool) -> Result<()> {
    press(r, "F11", appliance)
}

/// What a phone played is over: show CatosTV, not an empty App desktop.
///
/// Not on a dark TV: CatosTV is in front already, and the compositor takes the
/// chord for somebody's keys, which light the display (`crate::idle`).
pub fn show_shell_after_cast(r: &mut dyn Runner, appliance: bool) -> Result<()> {
    if crate::display::is_off(r) {
        return Ok(());
    }
    show_shell_workspace(r, appliance)
}

/// Bring the CatosTV window onto the App desktop, on top of the app, with
/// the keys (Quick settings or the volume panel over an app).
pub fn shell_over_app(r: &mut dyn Runner, appliance: bool) -> Result<()> {
    press(r, "F9", appliance)
}

/// Send the CatosTV window back to its own desktop (the app stays in front).
pub fn shell_off_app(r: &mut dyn Runner, appliance: bool) -> Result<()> {
    press(r, "F10", appliance)
}

pub fn config_path(home: &Path) -> PathBuf {
    if let Some(path) = std::env::var_os("CATOSTV_LABWC_RC") {
        return path.into();
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map_or_else(|| home.join(".config"), PathBuf::from)
        .join("labwc/rc.xml")
}

fn set_xml_block(xml: &mut String, start: &str, end: &str, body: &str) -> Result<()> {
    let begin = xml
        .find(start)
        .map(|index| index + start.len())
        .ok_or_else(|| Error::msg("TV output controls need the CatosTV labwc configuration"))?;
    let after = xml[begin..]
        .find(end)
        .ok_or_else(|| Error::msg("The TV output section in labwc is incomplete"))?;
    xml.replace_range(begin..begin + after, body);
    Ok(())
}

fn tv_output_xml(mut xml: String, connector: &str) -> Result<String> {
    if !connector.is_empty() && !crate::display::is_valid_output_name(connector) {
        return Err(Error::msg("Invalid TV output"));
    }
    let move_window = format!(
        r#"<action name="If">
          <query monitor="{connector}" />
          <else><action name="MoveToOutput" output="{connector}" /></else>
        </action>"#
    );
    let key = format!(
        "\n    <keybind key=\"W-A-F7\">\n      <action name=\"ForEach\">\n        <query identifier=\"*\" />\n        <then>{move_window}</then>\n      </action>\n    </keybind>\n    "
    );
    let rule = format!("\n      {move_window}\n      ");
    set_xml_block(
        &mut xml,
        "<!-- TV output shortcut -->",
        "<!-- End TV output shortcut -->",
        if connector.is_empty() { "\n    " } else { &key },
    )?;
    set_xml_block(
        &mut xml,
        "<!-- TV output window placement -->",
        "<!-- End TV output window placement -->",
        if connector.is_empty() {
            "\n      "
        } else {
            &rule
        },
    )?;
    Ok(xml)
}

/// Move windows without changing which outputs are active for HDMI audio.
pub fn set_tv_output(r: &mut dyn Runner, config: &Path, connector: &str) -> Result<()> {
    let _lock = CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let old = std::fs::read_to_string(config)?;
    let xml = tv_output_xml(old.clone(), connector)?;
    if xml != old {
        let temp = config.with_extension("xml.tmp");
        std::fs::write(&temp, xml)?;
        std::fs::rename(temp, config)?;
        r.run_ok(&Cmd::new("labwc").arg("--reconfigure"))?;
        std::thread::sleep(Duration::from_millis(150));
    }
    if !connector.is_empty() {
        press(r, "F7", true)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::{Output, fake::FakeRunner};

    #[test]
    fn android_yields_to_the_requested_screen() {
        use AndroidRecovery::{App, Shell};
        assert_eq!(android_recovery(true, true, false), Some(Shell));
        // The last app may still be Android after returning to Home.
        assert_eq!(android_recovery(true, true, true), Some(Shell));
        assert_eq!(android_recovery(true, false, false), Some(App));
        assert_eq!(android_recovery(true, false, true), None);
        assert_eq!(android_recovery(false, true, false), None);
    }

    #[test]
    fn android_windows_never_switch_the_desktop() {
        // A window Android opens on its own (boot, crash, updater) must not
        // pull the TV away from CatosTV; only the shell switches desktops.
        let all = rules();
        assert!(
            all[0].starts_with("<windowRule identifier=\"*\">"),
            "{}",
            all[0]
        );
        assert!(all[0].contains("<action name=\"SendToDesktop\" to=\"2\" follow=\"no\" />"));
        let follows: Vec<_> = all
            .iter()
            .filter(|r| r.contains("follow=\"yes\""))
            .collect();
        assert_eq!(follows.len(), 1);
        assert!(follows[0].starts_with("<windowRule identifier=\"catostv-shell\""));
        // No Maximize for Android windows: a sized configure is a display
        // re-plug to Waydroid's HAL. Windows' games forget their own size.
        let large: Vec<_> = all.iter().filter(|r| r.contains("\"Maximize\"")).collect();
        assert_eq!(
            large,
            [
                "<windowRule identifier=\"*\" type=\"normal\"> <action name=\"If\"> \
                 <query identifier=\"waydroid*\" /> <query identifier=\"zenity\" /> \
                 <query identifier=\"*kdialog\" /> \
                 <query identifier=\"steam_app_*\" /> <query identifier=\"*.exe\" /> \
                 <else><action name=\"Maximize\" /></else> </action> </windowRule>"
            ]
        );
    }

    /// The window rules, without comments.
    fn rules() -> Vec<String> {
        let rc = include_str!("../../../target-root/home/catostv/.config/labwc/rc.xml");
        let mut plain = String::new();
        for part in rc.split("<!--") {
            plain += part.split_once("-->").map_or(part, |(_, after)| after);
        }
        let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
        let all = plain.split("<windowRule ").skip(1);
        all.map(|r| {
            let end = match r.split_once('>').unwrap().0.ends_with('/') {
                true => r.find("/>").unwrap() + 2,
                false => r.find("</windowRule>").unwrap() + "</windowRule>".len(),
            };
            format!("<windowRule {}", &r[..end])
        })
        .collect()
    }

    #[test]
    fn only_small_windows_have_a_title_and_it_closes_them() {
        // Nobody is refused one in general: those that fill the TV don't show
        // it, and programs that draw their own get none.
        let none: Vec<_> = rules()
            .iter()
            .filter(|r| r.contains("serverDecoration=\"no\""))
            .map(|r| r.split('"').nth(1).unwrap().to_string())
            .collect();
        assert_eq!(
            none,
            ["catostv-shell", "waydroid*", "catostv-backdrop", "*", "*"]
        );
        assert!(!rules().iter().any(|r| r.contains("SetDecorations")));
        let rc = include_str!("../../../target-root/home/catostv/.config/labwc/rc.xml");
        for has in [
            "<name>CatosTV</name>",
            "<layout>:close</layout>",
            "<maximizedDecoration>none</maximizedDecoration>",
            "<policy>center</policy>",
            "<mousebind button=\"Left\" action=\"Click\"><action name=\"Close\" /></mousebind>",
        ] {
            assert!(rc.contains(has), "{has}");
        }
        // The theme is there, and as high as CatosTV thinks.
        let theme =
            include_str!("../../../target-root/usr/local/share/themes/CatosTV/labwc/themerc");
        let value = |key: &str| {
            let line = theme.lines().find_map(|l| l.strip_prefix(key));
            line.and_then(|v| v.trim_start_matches(':').trim().parse::<i32>().ok())
                .unwrap()
        };
        let title = value("window.button.height") + 2 * value("window.titlebar.padding.height");
        assert_eq!(title + value("border.width"), crate::desk::TITLE);
        for state in ["active", "inactive"] {
            for icon in ["close", "close_hover"] {
                let file = format!(
                    "{}/../../target-root/usr/local/share/themes/CatosTV/labwc/{icon}-{state}.svg",
                    env!("CARGO_MANIFEST_DIR")
                );
                assert!(
                    std::fs::read_to_string(&file).unwrap().starts_with("<svg"),
                    "{file}"
                );
            }
        }
    }

    #[test]
    fn a_press_beside_a_small_window_does_nothing() {
        // The plain window behind it must not come to the front of it.
        let rc = include_str!("../../../target-root/home/catostv/.config/labwc/rc.xml");
        let start = rc.find("<context name=\"Client\">").unwrap();
        let client = &rc[start..start + rc[start..].find("</context>").unwrap()];
        let but = format!("<query identifier=\"{}\" />", crate::backdrop::APP_ID);
        assert_eq!(client.matches("<mousebind ").count(), 3);
        assert_eq!(client.matches(but.as_str()).count(), 3);
        assert_eq!(
            client
                .matches("<else><action name=\"Focus\" /><action name=\"Raise\" /></else>")
                .count(),
            3
        );
        assert_eq!(client.matches("\"Raise\"").count(), 3);
    }

    #[test]
    fn catostv_has_the_keyboard_from_the_start() {
        // labwc focuses a new window, then runs the rules. The one for every
        // app sends CatosTV's window off to the App desktop, which takes the
        // focus from it, and coming back to a desktop that is shown already
        // does not return it: a keyboard did nothing on Home until the first
        // app had been opened. So the last thing its own rule does is Focus.
        let rc = include_str!("../../../target-root/home/catostv/.config/labwc/rc.xml");
        let start = rc.find("<windowRule identifier=\"catostv-shell\"").unwrap();
        let rule = &rc[start..start + rc[start..].find("</windowRule>").unwrap()];
        let home = rule
            .find("<action name=\"SendToDesktop\" to=\"1\" follow=\"yes\" />")
            .unwrap();
        let focus = rule.find("<action name=\"Focus\" />");
        assert!(focus.is_some_and(|f| f > home), "{rule}");
        assert!(
            rc.find("<windowRule identifier=\"*\" type=\"normal\">")
                .unwrap()
                < start
        );
    }

    #[test]
    fn only_its_own_window_is_on_catostvs_desktop() {
        // Home leads to that desktop, so an app that sits on it cannot be
        // left with Home, and disappears behind Quick settings. A film opened
        // in Files did both: its window is called catostv-files-player, and
        // the rule was for `catostv-*`.
        let rc = include_str!("../../../target-root/home/catostv/.config/labwc/rc.xml");
        let at_home: Vec<&str> = rc
            .split("<windowRule ")
            .skip(1)
            .filter_map(|r| r.split_once("</windowRule>").map(|(rule, _)| rule))
            .filter(|rule| rule.contains("<action name=\"SendToDesktop\" to=\"1\""))
            .filter_map(|rule| rule.split('"').nth(1))
            .collect();
        assert_eq!(at_home, ["catostv-shell"]);
    }

    #[test]
    fn a_cast_that_ends_does_not_light_a_dark_tv() {
        let mut r = FakeRunner::new();
        r.push(Output::ok("HDMI-A-1 off\n"));
        show_shell_after_cast(&mut r, true).unwrap();
        assert_eq!(r.seen.len(), 1, "nothing is pressed");
        r.push(Output::ok("HDMI-A-1 on\n"));
        show_shell_after_cast(&mut r, true).unwrap();
        assert!(r.seen[2].display().contains("F11"));
    }

    #[test]
    fn wtype_chord() {
        let mut r = FakeRunner::new();
        show_app_workspace(&mut r, true).unwrap();
        assert_eq!(
            r.seen[0].display(),
            "wtype -M logo -M alt -k F12 -m alt -m logo"
        );
        assert!(show_shell_workspace(&mut r, false).is_err());
        assert_eq!(r.seen.len(), 1);
    }

    #[test]
    fn tv_output_config_can_be_replaced_and_cleared() {
        let original = include_str!("../../../target-root/home/catostv/.config/labwc/rc.xml");
        let selected = tv_output_xml(original.into(), "DP-1").unwrap();
        assert!(selected.contains("key=\"W-A-F7\""));
        assert!(selected.contains("monitor=\"DP-1\""));
        assert!(
            !tv_output_xml(selected.clone(), "HDMI-A-1")
                .unwrap()
                .contains("DP-1")
        );
        assert_eq!(tv_output_xml(selected, "").unwrap(), original);
        assert!(tv_output_xml(original.into(), "<bad>").is_err());
    }

    #[test]
    fn installed_rc_xml_binds_the_reserved_chords() {
        let rc = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target-root/home/catostv/.config/labwc/rc.xml"
        ))
        .expect("rc.xml present in repo");
        let block = |chord: &str| {
            let start = rc
                .find(&format!("key=\"{chord}\""))
                .unwrap_or_else(|| panic!("rc.xml lacks keybind {chord}"));
            rc[start..start + rc[start..].find("</keybind>").unwrap()].to_string()
        };
        for (chord, desktop) in [(SHOW_SHELL_KEYBIND, "1"), (SHOW_APP_KEYBIND, "2")] {
            let b = block(chord);
            assert!(
                b.contains(&format!("GoToDesktop\" to=\"{desktop}\"")),
                "{chord} must go to desktop {desktop}: {b}"
            );
        }
        for (chord, desktop) in [(OVER_APP_KEYBIND, "2"), (LEAVE_APP_KEYBIND, "1")] {
            let b = block(chord);
            assert!(b.contains("<query identifier=\"catostv-shell\" />"), "{b}");
            assert!(
                b.contains(&format!("SendToDesktop\" to=\"{desktop}\" follow=\"no\"")),
                "{chord}: {b}"
            );
        }
        // Every way to the CatosTV desktop takes the window back there
        // first, in case it was over an app.
        for (at, _) in rc.match_indices("<action name=\"GoToDesktop\" to=\"1\" />") {
            let before = &rc[..at];
            let kb = before.rfind("<keybind").unwrap();
            assert!(
                before[kb..].contains("<query identifier=\"catostv-shell\" />"),
                "{}",
                &rc[kb..at]
            );
        }
    }
}
