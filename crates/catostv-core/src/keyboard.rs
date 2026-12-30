//! Keyboard layouts offered by the installer.
//!
//! The layout is an XKB layout name. It is applied:
//! * live, in the installer session, by rewriting labwc's `environment`
//!   file (`XKB_DEFAULT_LAYOUT=…`) and running `labwc --reconfigure`
//!   (labwc re-reads environment files on reconfigure, labwc-config(5));
//! * on the installed system, in `/home/catostv/.config/labwc/environment`
//!   (Wayland session) and `/etc/vconsole.conf` (text console, rarely seen).

use std::path::{Path, PathBuf};

use crate::process::{Cmd, Runner};
use crate::{Error, Result, env};

/// `(xkb layout, label, console keymap)`. The first entry is the default.
/// Console keymap names are from kbd's `/usr/share/kbd/keymaps` (verify a
/// new one with `localectl list-keymaps` on Arch before adding it).
pub const LAYOUTS: &[(&str, &str, &str)] = &[
    ("us", "English (US)", "us"),
    ("gb", "English (UK)", "uk"),
    ("de", "German", "de-latin1"),
    ("fr", "French", "fr"),
    ("es", "Spanish", "es"),
    ("latam", "Spanish (Latin America)", "la-latin1"),
    ("it", "Italian", "it"),
    ("pt", "Portuguese", "pt-latin1"),
    ("br", "Portuguese (Brazil)", "br-abnt2"),
    ("nl", "Dutch", "nl"),
    ("be", "Belgian", "be-latin1"),
    ("ch", "Swiss", "fr_CH"),
    ("se", "Swedish", "sv-latin1"),
    ("no", "Norwegian", "no-latin1"),
    ("dk", "Danish", "dk-latin1"),
    ("fi", "Finnish", "fi"),
    ("pl", "Polish", "pl"),
    ("cz", "Czech", "cz"),
    ("hu", "Hungarian", "hu"),
    ("tr", "Turkish", "trq"),
    ("gr", "Greek", "gr"),
    ("ru", "Russian", "ru"),
    ("ua", "Ukrainian", "ua"),
    ("jp", "Japanese", "jp106"),
    ("kr", "Korean", "us"),
    ("in", "Hindi (Devanagari)", "us"),
    ("ara", "Arabic", "us"),
    ("il", "Hebrew", "us"),
];

pub const DEFAULT: &str = "us";

pub fn is_valid(layout: &str) -> bool {
    LAYOUTS.iter().any(|(l, _, _)| *l == layout)
}

pub fn label(layout: &str) -> &'static str {
    LAYOUTS
        .iter()
        .find(|(l, _, _)| *l == layout)
        .map(|(_, n, _)| *n)
        .unwrap_or("English (US)")
}

pub fn console_keymap(layout: &str) -> &'static str {
    LAYOUTS
        .iter()
        .find(|(l, _, _)| *l == layout)
        .map(|(_, _, k)| *k)
        .unwrap_or("us")
}

const LAYOUT_VAR: &str = "XKB_DEFAULT_LAYOUT=";

pub fn layout_from_environment(text: &str) -> &str {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix(LAYOUT_VAR))
        .next_back()
        .unwrap_or(DEFAULT)
}

/// Replace (or add) `XKB_DEFAULT_LAYOUT=` in a labwc `environment` file,
/// keeping every other line.
pub fn set_layout_in_environment(text: &str, layout: &str) -> String {
    let mut out: Vec<String> = text
        .lines()
        .filter(|l| !l.trim_start().starts_with(LAYOUT_VAR))
        .map(str::to_string)
        .collect();
    out.insert(0, format!("{LAYOUT_VAR}{layout}"));
    let mut s = out.join("\n");
    s.push('\n');
    s
}

pub fn environment_path(home: &Path) -> std::path::PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
        .join("labwc/environment")
}

/// That file, and the copy the compositor goes by while HDR is on
/// (`catostv-session`).
pub fn environment_paths(home: &Path) -> [PathBuf; 2] {
    let copy = env::runtime_dir().join("catostv-labwc-hdr/environment");
    [environment_path(home), copy]
}

/// Use another layout. `paths` are the [`environment_paths`]: the first is made
/// if it isn't there, the copy never is.
pub fn apply_layout(r: &mut dyn Runner, paths: &[PathBuf], layout: &str) -> Result<()> {
    if !is_valid(layout) {
        return Err(Error::msg("Unknown keyboard layout"));
    }
    for (i, path) in paths.iter().enumerate() {
        let old = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && i == 0 => String::new(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, set_layout_in_environment(&old, layout))?;
        std::fs::rename(temp, path)?;
    }
    r.run_ok(&Cmd::new("labwc").arg("--reconfigure"))?;
    Ok(())
}

/// `/etc/vconsole.conf` for the installed system.
pub fn vconsole_conf(layout: &str) -> String {
    format!("KEYMAP={}\nXKBLAYOUT={layout}\n", console_keymap(layout))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeRunner;
    use crate::testutil::TempDir;

    #[test]
    fn layouts_are_unique_and_safe() {
        let mut seen = std::collections::HashSet::new();
        for (l, name, km) in LAYOUTS {
            assert!(seen.insert(*l), "duplicate {l}");
            assert!(!name.is_empty());
            for s in [l, km] {
                assert!(
                    s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)),
                    "{s}"
                );
            }
        }
        assert_eq!(LAYOUTS[0].0, DEFAULT);
        assert!(is_valid("de"));
        assert!(!is_valid("de; rm -rf /"));
    }

    #[test]
    fn a_new_layout_is_used_with_hdr_too() {
        let dir = TempDir::new("layout-hdr");
        let files = [
            dir.path().join("labwc/environment"),
            dir.path().join("hdr/environment"),
        ];
        let text = |i: usize| std::fs::read_to_string(&files[i]).unwrap();
        let mut r = FakeRunner::new();
        apply_layout(&mut r, &files, "de").unwrap();
        assert_eq!(text(0), "XKB_DEFAULT_LAYOUT=de\n");
        assert!(!files[1].exists(), "no HDR, no copy");
        // The compositor goes by its copy while HDR is on.
        dir.write(
            "hdr/environment",
            "XKB_DEFAULT_LAYOUT=de\nXCURSOR_SIZE=32\n",
        );
        apply_layout(&mut r, &files, "fr").unwrap();
        assert_eq!(text(0), "XKB_DEFAULT_LAYOUT=fr\n");
        assert_eq!(text(1), "XKB_DEFAULT_LAYOUT=fr\nXCURSOR_SIZE=32\n");
        let seen: Vec<String> = r.seen.iter().map(Cmd::display).collect();
        assert_eq!(seen, ["labwc --reconfigure"; 2]);
        assert!(apply_layout(&mut r, &files, "de; true").is_err());
        assert_eq!(text(1), "XKB_DEFAULT_LAYOUT=fr\nXCURSOR_SIZE=32\n");
    }

    #[test]
    fn environment_rewrite_keeps_other_lines() {
        let env = "XKB_DEFAULT_LAYOUT=us\nMOZ_ENABLE_WAYLAND=1\n";
        assert_eq!(
            set_layout_in_environment(env, "de"),
            "XKB_DEFAULT_LAYOUT=de\nMOZ_ENABLE_WAYLAND=1\n"
        );
        assert_eq!(
            set_layout_in_environment("", "fr"),
            "XKB_DEFAULT_LAYOUT=fr\n"
        );
        assert_eq!(vconsole_conf("gb"), "KEYMAP=uk\nXKBLAYOUT=gb\n");
        assert_eq!(layout_from_environment(env), "us");
        assert_eq!(
            layout_from_environment("XKB_DEFAULT_LAYOUT=us\nXKB_DEFAULT_LAYOUT=fr"),
            "fr"
        );
    }
}
