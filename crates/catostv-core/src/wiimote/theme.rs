//! How the system's pointer looks while there is a Wii Remote.
//!
//! The hands are drawn by `catostv-overlay`, over everything. The system's
//! pointer is where the first of them is, and must not be seen: it gets a
//! cursor theme of clear pixels ([`Look::Unseen`]). Where the overlay cannot
//! draw, the pointer itself is the hand ([`Look::Hand`]).
//!
//! The compositor draws the pointer with the cursor theme its `environment`
//! file names; it reads that file again on `labwc --reconfigure`. For a theme
//! of ours there is one more line in the file, after the one that was there
//! already (the last one counts). Taking it out again brings back whatever
//! the TV had before.
//!
//! Who follows: programs that ask the compositor for a shape by its name
//! (browsers) and, through the desktop settings, GTK programs do at once.
//! Others read `XCURSOR_THEME` when they start; the shell gives them the
//! TV's own theme ([`for_apps`]), for whoever uses a mouse later.

use crate::process::{Cmd, Runner};
use crate::{Result, key_mapper, keyboard};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The hand's cursor theme (`assets/wii-hand/draw.py`).
const HAND: &str = "CatosTV-Wii";
/// The one of clear pixels.
const UNSEEN: &str = "CatosTV-Unseen";
const ICONS: &str = "/usr/share/icons";
/// For a TV whose file names no theme at all.
const USUAL: &str = "Adwaita";
const VAR: &str = "XCURSOR_THEME";

/// What the system's pointer looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// As the TV has it: an arrow.
    Usual,
    /// The Wii hand.
    Hand,
    /// Not at all: something else shows where it is.
    Unseen,
}

impl Look {
    fn theme(self) -> Option<&'static str> {
        match self {
            Self::Usual => None,
            Self::Hand => Some(HAND),
            Self::Unseen => Some(UNSEEN),
        }
    }
}

fn is_ours(theme: &str) -> bool {
    [HAND, UNSEEN].contains(&theme)
}

/// The theme a line of the file names.
fn theme(line: &str) -> Option<&str> {
    let (name, value) = line.split_once('=')?;
    (name.trim() == VAR).then_some(value.trim())
}

/// The cursor theme an `environment` file asks for.
pub fn named(environment: &str) -> Option<&str> {
    environment.lines().filter_map(theme).next_back()
}

fn with(environment: &str, look: Look) -> String {
    let mut lines: Vec<String> = environment
        .lines()
        .filter(|l| !theme(l).is_some_and(is_ours))
        .map(Into::into)
        .collect();
    if let Some(ours) = look.theme() {
        lines.push(format!("{VAR}={ours}"));
    } else if named(environment).is_some() && !lines.iter().any(|l| theme(l).is_some()) {
        // The compositor keeps what a missing line does not change.
        lines.push(format!("{VAR}={USUAL}"));
    }
    lines.iter().map(|l| format!("{l}\n")).collect()
}

/// Whether our themes are there to be used (not in the installer's session).
pub fn installed() -> bool {
    [HAND, UNSEEN]
        .iter()
        .all(|t| Path::new(ICONS).join(t).join("index.theme").is_file())
}

/// The compositor's `environment` files.
pub fn environments() -> [PathBuf; 2] {
    let home = std::env::var_os("HOME").unwrap_or_default();
    keyboard::environment_paths(Path::new(&home))
}

/// Give the system's pointer this look. Does nothing when it has it already.
pub fn show(r: &mut dyn Runner, environments: &[PathBuf], look: Look) -> Result<()> {
    let mut before = Vec::new();
    for file in environments {
        let old = match std::fs::read_to_string(file) {
            Ok(text) => text,
            // No HDR, or not a session of ours.
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if named(&old).filter(|t| is_ours(t)) != look.theme() {
            key_mapper::write_atomic(file, &with(&old, look), 0o644)?;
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
    let _ = r.run(&match look.theme() {
        Some(ours) => Cmd::new("gsettings").arg("set").args(key).arg(ours),
        None => Cmd::new("gsettings").arg("reset").args(key),
    });
    Ok(())
}

/// The theme for a program that is about to start.
pub fn for_apps() -> Option<String> {
    let text = std::fs::read_to_string(&environments()[0]).ok()?;
    named(&with(&text, Look::Usual)).map(Into::into)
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
        show(&mut r, &files, Look::Usual).unwrap();
        assert!(r.seen.is_empty(), "nothing to do");

        show(&mut r, &files, Look::Hand).unwrap();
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
        show(&mut r, &files, Look::Hand).unwrap();
        assert_eq!(r.seen.len(), 2, "once is enough");

        show(&mut r, &files, Look::Usual).unwrap();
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
    fn one_look_follows_another() {
        let dir = TempDir::new("wii-theme-looks");
        let files = [dir.write("labwc/environment", TV)];
        let mut r = FakeRunner::new();
        for (look, line) in [
            (Look::Unseen, "XCURSOR_THEME=CatosTV-Unseen\n"),
            (Look::Hand, "XCURSOR_THEME=CatosTV-Wii\n"),
            (Look::Unseen, "XCURSOR_THEME=CatosTV-Unseen\n"),
            (Look::Usual, ""),
        ] {
            show(&mut r, &files, look).unwrap();
            let text = std::fs::read_to_string(&files[0]).unwrap();
            assert_eq!(text, format!("{TV}{line}"), "{look:?}");
            show(&mut r, &files, look).unwrap();
        }
        assert_eq!(r.seen.len(), 8, "each told once");
        // A program is started with what the TV has.
        let unseen = with(TV, Look::Unseen);
        assert_eq!(named(&with(&unseen, Look::Usual)), Some("Adwaita"));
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
        show(&mut r, &files, Look::Hand).unwrap();
        assert_eq!(both(), [&*hand, &*hand]);
        assert_eq!(r.seen.len(), 2, "told once");
        // HDR was switched on just now, with a copy from before the hand.
        std::fs::write(&files[1], TV).unwrap();
        show(&mut r, &files, Look::Hand).unwrap();
        assert_eq!(both(), [&*hand, &*hand]);
        assert_eq!(r.seen.len(), 4);
        // It didn't work: neither says so.
        r.push(crate::process::Output::failed(1, "LABWC_PID not set"));
        assert!(show(&mut r, &files, Look::Usual).is_err());
        assert_eq!(both(), [&*hand, &*hand]);
        show(&mut r, &files, Look::Usual).unwrap();
        assert_eq!(both(), [TV, TV]);
    }

    #[test]
    fn the_theme_the_user_chose_comes_back() {
        let own = "XCURSOR_THEME = Adwaita\n# XCURSOR_THEME=Old\n XCURSOR_THEME=Breeze\n";
        assert_eq!(named(own), Some("Breeze"));
        assert_eq!(with(&with(own, Look::Hand), Look::Usual), own);
        // Twice in there (a file somebody edited): both go.
        let twice = with(own, Look::Hand) + "XCURSOR_THEME=CatosTV-Unseen\n";
        assert_eq!(with(&twice, Look::Usual), own);
    }

    #[test]
    fn a_file_without_a_theme_gets_the_usual_one_back() {
        assert_eq!(named("A=1\n"), None);
        let hand = with("A=1\n", Look::Hand);
        assert_eq!(hand, "A=1\nXCURSOR_THEME=CatosTV-Wii\n");
        assert_eq!(with(&hand, Look::Usual), "A=1\nXCURSOR_THEME=Adwaita\n");
        assert_eq!(with("A=1\n", Look::Usual), "A=1\n");
    }

    #[test]
    fn the_themes_are_shipped_and_know_every_name() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target-root");
        let icons = root.join(ICONS.trim_start_matches('/'));
        let index = std::fs::read_to_string(icons.join(HAND).join("index.theme")).unwrap();
        // For the shapes a hand cannot show (resizing, not allowed).
        assert!(index.lines().any(|l| l == format!("Inherits={USUAL}")));
        // Nothing is ever to be seen of the other one.
        let index = std::fs::read_to_string(icons.join(UNSEEN).join("index.theme")).unwrap();
        assert!(!index.contains("Inherits"));

        // The links are made on the TV: try that on a copy.
        let dir = TempDir::new("wii-cursors");
        for theme in [HAND, UNSEEN] {
            let to = dir.path().join(theme).join("cursors");
            std::fs::create_dir_all(&to).unwrap();
            for f in std::fs::read_dir(icons.join(theme).join("cursors")).unwrap() {
                let f = f.unwrap();
                std::fs::copy(f.path(), to.join(f.file_name())).unwrap();
            }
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
        for (theme, name, picture) in [
            (HAND, "left_ptr", "default"),
            (HAND, "pointer", "default"),
            (HAND, "text", "default"),
            (HAND, "all-scroll", "grab"),
            (HAND, "move", "grabbing"),
            (UNSEEN, "left_ptr", "default"),
            (UNSEEN, "not-allowed", "default"),
            (UNSEEN, "hand2", "default"),
            (UNSEEN, "ew-resize", "default"),
            (UNSEEN, "xterm", "default"),
        ] {
            let link = dir.path().join(theme).join("cursors").join(name);
            let link = std::fs::read_link(link).unwrap();
            assert_eq!(link, Path::new(picture), "{theme} {name}");
        }
        for step in ["usr/local/lib/catostv/post-install", "../scripts/deploy.sh"] {
            let text = std::fs::read_to_string(root.join(step)).unwrap();
            assert!(
                text.contains("/usr/local/lib/catostv/wii-cursors"),
                "{step}"
            );
        }
    }

    /// Every shape a program can name (wlroots, CSS) has a picture of its
    /// own in the theme of clear pixels: a missing one would be seen.
    #[test]
    fn no_shape_is_left_out() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target-root");
        let script =
            std::fs::read_to_string(root.join("usr/local/lib/catostv/wii-cursors")).unwrap();
        let named: Vec<&str> = script
            .split_once(UNSEEN)
            .unwrap()
            .1
            .split_ascii_whitespace()
            .collect();
        for shape in "default context-menu help pointer progress wait cell crosshair text \
            vertical-text alias copy move no-drop not-allowed grab grabbing e-resize n-resize \
            ne-resize nw-resize s-resize se-resize sw-resize w-resize ew-resize ns-resize \
            nesw-resize nwse-resize col-resize row-resize all-scroll zoom-in zoom-out dnd-ask \
            all-resize left_ptr"
            .split_ascii_whitespace()
        {
            assert!(named.contains(&shape), "{shape}");
        }
    }

    #[test]
    fn no_file_no_theme() {
        let dir = TempDir::new("wii-no-theme");
        let mut r = FakeRunner::new();
        let file = dir.path().join("labwc/environment");
        show(&mut r, std::slice::from_ref(&file), Look::Hand).unwrap();
        assert!(!file.exists() && r.seen.is_empty());
    }

    #[test]
    fn a_compositor_that_does_not_answer_is_an_error() {
        let dir = TempDir::new("wii-theme-fails");
        let file = dir.write("environment", TV);
        let mut r = FakeRunner::new();
        r.push(crate::process::Output::failed(1, "LABWC_PID not set"));
        let files = std::slice::from_ref(&file);
        assert!(show(&mut r, files, Look::Hand).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), TV);
        // It is tried again, and the settings GTK reads may be missing.
        r.push(crate::process::Output::ok(""));
        r.push(crate::process::Output::failed(1, "No such schema"));
        show(&mut r, files, Look::Hand).unwrap();
        assert_eq!(named(&std::fs::read_to_string(&file).unwrap()), Some(HAND));
    }
}
