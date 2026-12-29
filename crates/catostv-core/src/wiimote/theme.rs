//! The system's pointer as the Wii hand.
//!
//! In CatosTV itself the shell draws the hand. Everywhere else the
//! compositor draws the pointer, with the cursor theme its `environment` file
//! names; it reads that file again on `labwc --reconfigure`. While a Wii
//! Remote is connected there is one more line in the file, after the one
//! that was there already (the last one counts). Taking it out again brings
//! back whatever the TV had before.
//!
//! Who follows: programs that ask the compositor for a shape by its name
//! (browsers) and, through the desktop settings, GTK programs do at once.
//! Others read `XCURSOR_THEME` when they start, so the shell gives it to
//! what it launches ([`for_apps`]).

use crate::process::{Cmd, Runner};
use crate::{Result, env, key_mapper, keyboard};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The hand's cursor theme (`assets/wii-hand/draw.py`).
pub const HAND: &str = "CatosTV-Wii";
const INDEX: &str = "/usr/share/icons/CatosTV-Wii/index.theme";
/// For a TV whose file names no theme at all.
const USUAL: &str = "Adwaita";
const VAR: &str = "XCURSOR_THEME";

/// The theme a line of the file names.
fn theme(line: &str) -> Option<&str> {
    let (name, value) = line.split_once('=')?;
    (name.trim() == VAR).then_some(value.trim())
}

/// The cursor theme an `environment` file asks for.
pub fn named(environment: &str) -> Option<&str> {
    environment.lines().filter_map(theme).next_back()
}

fn with(environment: &str, hand: bool) -> String {
    let mut lines: Vec<String> = environment
        .lines()
        .filter(|l| theme(l) != Some(HAND))
        .map(Into::into)
        .collect();
    if hand {
        lines.push(format!("{VAR}={HAND}"));
    } else if named(environment).is_some() && !lines.iter().any(|l| theme(l).is_some()) {
        // The compositor keeps what a missing line does not change.
        lines.push(format!("{VAR}={USUAL}"));
    }
    lines.iter().map(|l| format!("{l}\n")).collect()
}

/// Whether the hand is there to be used (not in the installer's session).
pub fn installed() -> bool {
    Path::new(INDEX).is_file()
}

/// The compositor's `environment` file.
fn environment() -> PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    keyboard::environment_path(Path::new(&home))
}

/// That file, and the copy the compositor goes by while HDR is on
/// (`catostv-session`).
pub fn environments() -> [PathBuf; 2] {
    let copy = env::runtime_dir().join("catostv-labwc-hdr/environment");
    [environment(), copy]
}

/// Make the hand the system's pointer, or no longer. Does nothing when it is
/// that way already.
pub fn show(r: &mut dyn Runner, environments: &[PathBuf], hand: bool) -> Result<()> {
    let mut before = Vec::new();
    for file in environments {
        let old = match std::fs::read_to_string(file) {
            Ok(text) => text,
            // No HDR, or not a session of ours.
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if (named(&old) == Some(HAND)) != hand {
            key_mapper::write_atomic(file, &with(&old, hand), 0o644)?;
            before.push((file, old));
        }
    }
    if before.is_empty() {
        return Ok(());
    }
    if let Err(e) = r.run_ok(&Cmd::new("labwc").arg("--reconfigure")) {
        // What the file says is what is on the screen.
        for (file, old) in before {
            key_mapper::write_atomic(file, &old, 0o644)?;
        }
        return Err(e);
    }
    // GTK programs go by the desktop settings. Where there are none, they
    // keep the arrow.
    let key = ["org.gnome.desktop.interface", "cursor-theme"];
    let _ = r.run(&match hand {
        true => Cmd::new("gsettings").arg("set").args(key).arg(HAND),
        false => Cmd::new("gsettings").arg("reset").args(key),
    });
    Ok(())
}

/// The theme for a program that is about to start.
pub fn for_apps() -> Option<String> {
    let text = std::fs::read_to_string(environment()).ok()?;
    named(&text).map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeRunner;
    use crate::testutil::TempDir;

    const TV: &str =
        "XKB_DEFAULT_LAYOUT=de\nMOZ_ENABLE_WAYLAND=1\nXCURSOR_THEME=Adwaita\nXCURSOR_SIZE=32\n";

    fn commands(r: &FakeRunner) -> Vec<String> {
        r.seen
            .iter()
            .map(|c| format!("{} {}", c.program, c.args.join(" ")))
            .collect()
    }

    #[test]
    fn the_hand_comes_and_goes_and_leaves_no_trace() {
        let dir = TempDir::new("wii-theme");
        let file = dir.write("labwc/environment", TV);
        let files = [file.clone(), dir.path().join("hdr/environment")];
        let mut r = FakeRunner::new();
        show(&mut r, &files, false).unwrap();
        assert!(r.seen.is_empty(), "nothing to do");

        show(&mut r, &files, true).unwrap();
        assert!(!files[1].exists(), "no HDR");
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, format!("{TV}XCURSOR_THEME=CatosTV-Wii\n"));
        assert_eq!(named(&text), Some(HAND));
        assert_eq!(
            commands(&r),
            [
                "labwc --reconfigure",
                "gsettings set org.gnome.desktop.interface cursor-theme CatosTV-Wii",
            ]
        );
        show(&mut r, &files, true).unwrap();
        assert_eq!(r.seen.len(), 2, "once is enough");

        show(&mut r, &files, false).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), TV);
        assert_eq!(
            commands(&r)[2..],
            [
                "labwc --reconfigure",
                "gsettings reset org.gnome.desktop.interface cursor-theme",
            ]
        );
    }

    #[test]
    fn with_hdr_the_compositor_has_a_copy() {
        let dir = TempDir::new("wii-theme-hdr");
        let files = [
            dir.write("labwc/environment", TV),
            dir.write("hdr/environment", TV),
        ];
        let both = || {
            files
                .each_ref()
                .map(|f| std::fs::read_to_string(f).unwrap())
        };
        let hand = format!("{TV}XCURSOR_THEME=CatosTV-Wii\n");
        let mut r = FakeRunner::new();
        show(&mut r, &files, true).unwrap();
        assert_eq!(both(), [&*hand, &*hand]);
        assert_eq!(r.seen.len(), 2, "told once");
        // HDR was switched on just now, with a copy from before the hand.
        std::fs::write(&files[1], TV).unwrap();
        show(&mut r, &files, true).unwrap();
        assert_eq!(both(), [&*hand, &*hand]);
        assert_eq!(r.seen.len(), 4);
        // It didn't work: neither says so.
        r.push(crate::process::Output::failed(1, "LABWC_PID not set"));
        assert!(show(&mut r, &files, false).is_err());
        assert_eq!(both(), [&*hand, &*hand]);
        show(&mut r, &files, false).unwrap();
        assert_eq!(both(), [TV, TV]);
    }

    #[test]
    fn the_theme_the_user_chose_comes_back() {
        let own = "XCURSOR_THEME = Adwaita\n# XCURSOR_THEME=Old\n XCURSOR_THEME=Breeze\n";
        assert_eq!(named(own), Some("Breeze"));
        assert_eq!(with(&with(own, true), false), own);
        // Twice in there (a file somebody edited): both go.
        assert_eq!(with(&with(&with(own, true), true), false), own);
    }

    #[test]
    fn a_file_without_a_theme_gets_the_usual_one_back() {
        assert_eq!(named("A=1\n"), None);
        let hand = with("A=1\n", true);
        assert_eq!(hand, "A=1\nXCURSOR_THEME=CatosTV-Wii\n");
        assert_eq!(with(&hand, false), "A=1\nXCURSOR_THEME=Adwaita\n");
        assert_eq!(with("A=1\n", false), "A=1\n");
    }

    #[test]
    fn the_theme_is_shipped_and_knows_every_name() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target-root");
        let theme = root.join(INDEX.trim_start_matches('/'));
        let index = std::fs::read_to_string(&theme).unwrap();
        // For the shapes a hand cannot show (resizing, not allowed).
        assert!(index.lines().any(|l| l == format!("Inherits={USUAL}")));

        // The links are made on the TV: try that on a copy.
        let dir = TempDir::new("wii-cursors");
        for name in ["default", "grab", "grabbing"] {
            let from = theme.parent().unwrap().join("cursors").join(name);
            std::fs::copy(from, dir.path().join(name)).unwrap();
        }
        let script = root.join("usr/local/lib/catostv/wii-cursors");
        for _ in 0..2 {
            let done = std::process::Command::new("bash")
                .arg(&script)
                .arg(dir.path())
                .status()
                .unwrap();
            assert!(done.success());
        }
        for (name, picture) in [
            ("left_ptr", "default"),
            ("pointer", "default"),
            ("text", "default"),
            ("all-scroll", "grab"),
            ("move", "grabbing"),
        ] {
            let link = std::fs::read_link(dir.path().join(name)).unwrap();
            assert_eq!(link, Path::new(picture), "{name}");
        }
        for step in ["usr/local/lib/catostv/post-install", "../scripts/deploy.sh"] {
            let text = std::fs::read_to_string(root.join(step)).unwrap();
            assert!(
                text.contains("/usr/local/lib/catostv/wii-cursors"),
                "{step}"
            );
        }
    }

    #[test]
    fn no_file_no_theme() {
        let dir = TempDir::new("wii-no-theme");
        let mut r = FakeRunner::new();
        let file = dir.path().join("labwc/environment");
        show(&mut r, std::slice::from_ref(&file), true).unwrap();
        assert!(!file.exists() && r.seen.is_empty());
    }

    #[test]
    fn a_compositor_that_does_not_answer_is_an_error() {
        let dir = TempDir::new("wii-theme-fails");
        let file = dir.write("environment", TV);
        let mut r = FakeRunner::new();
        r.push(crate::process::Output::failed(1, "LABWC_PID not set"));
        let files = std::slice::from_ref(&file);
        assert!(show(&mut r, files, true).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), TV);
        // It is tried again, and the settings GTK reads may be missing.
        r.push(crate::process::Output::ok(""));
        r.push(crate::process::Output::failed(1, "No such schema"));
        show(&mut r, files, true).unwrap();
        assert_eq!(named(&std::fs::read_to_string(&file).unwrap()), Some(HAND));
    }
}
