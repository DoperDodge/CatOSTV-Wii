//! What an app from the Store may use, in the words of a TV: the page
//! *Permissions* in the app's options.
//!
//! An app asks for what it wants in its Flatpak, and gets that without a
//! question. Here the user can take something away from it, or give it
//! something its maker left out (a game its controllers, a browser the
//! Downloads folder). Flatpak keeps these changes itself, for this app alone
//! (`flatpak override --user`), and [`Permit::Reset`] undoes them all. They count from
//! the app's next start.
//!
//! Only what a person can judge is here. What an app needs to run at all, like
//! the graphics chip and its window, isn't.

use crate::error::{Error, Result};
use crate::flatpak::is_valid_app_id;
use crate::process::{Cmd, Runner};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Internet,
    Files,
    Drives,
    Devices,
    Sound,
    Bluetooth,
}

/// What the user does about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permit {
    /// Let the app use that much of it ([`Permission::choices`]).
    Change(Permission, usize),
    /// As its maker made it.
    Reset,
}

/// Where removable drives are mounted.
const DRIVES: [&str; 3] = ["/run/media", "/media", "/mnt"];
/// The folders of the user that Flatpak has names for.
const FOLDERS: [&str; 7] = [
    "xdg-desktop",
    "xdg-documents",
    "xdg-download",
    "xdg-music",
    "xdg-pictures",
    "xdg-public-share",
    "xdg-videos",
];

impl Permission {
    pub const ALL: [Self; 6] = [
        Self::Internet,
        Self::Files,
        Self::Drives,
        Self::Devices,
        Self::Sound,
        Self::Bluetooth,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Internet => "Internet",
            Self::Files => "Your files",
            Self::Drives => "USB sticks and drives",
            Self::Devices => "Controllers and devices",
            Self::Sound => "Sound and microphone",
            Self::Bluetooth => "Bluetooth",
        }
    }

    /// From nothing to everything.
    pub fn choices(self) -> &'static [&'static str] {
        match self {
            Self::Files => &["No", "Downloads", "All of them"],
            Self::Devices => &["No", "Controllers", "All, the camera too"],
            _ => &["No", "Yes"],
        }
    }
}

/// What one app may use at the moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions {
    shared: BTreeSet<String>,
    sockets: BTreeSet<String>,
    devices: BTreeSet<String>,
    features: BTreeSet<String>,
    filesystems: BTreeSet<String>,
    /// The user changed something.
    pub changed: bool,
}

impl Permissions {
    /// From `flatpak info --show-permissions`: what the app asks for, with the
    /// user's changes.
    pub fn parse(text: &str) -> Self {
        let mut all = Self::default();
        let mut here = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                here = line == "[Context]";
            }
            let Some((key, list)) = line.split_once('=').filter(|_| here) else {
                continue;
            };
            let set = match key {
                "shared" => &mut all.shared,
                "sockets" => &mut all.sockets,
                "devices" => &mut all.devices,
                "features" => &mut all.features,
                "filesystems" => &mut all.filesystems,
                _ => continue,
            };
            // `if:all:!has-input-device`: only under that condition.
            let under = |item: &str| {
                let mut parts = item.strip_prefix("if:")?.splitn(2, ':');
                Some((parts.next()?.to_string(), met(parts.next()?)))
            };
            let never: Vec<String> = list
                .split(';')
                .filter_map(under)
                .filter_map(|(what, met)| (!met).then_some(what))
                .collect();
            set.extend(
                list.split(';')
                    .filter(|i| !i.is_empty() && !i.starts_with("if:"))
                    .map(|i| {
                        // (`:ro`, `:create`: how, which is not asked here.)
                        i.split(':').next().unwrap_or(i).to_string()
                    })
                    .filter(|i| !never.contains(i)),
            );
        }
        all
    }

    fn everything(&self) -> bool {
        self.filesystems.contains("host")
    }

    fn has(&self, place: &str) -> bool {
        self.filesystems.contains(place)
    }

    fn denied(&self, place: &str) -> bool {
        self.filesystems.contains(&format!("!{place}"))
    }

    /// Which of [`Permission::choices`] it is.
    pub fn level(&self, what: Permission) -> usize {
        usize::from(match what {
            Permission::Internet => self.shared.contains("network"),
            Permission::Sound => self.sockets.contains("pulseaudio"),
            Permission::Bluetooth => self.features.contains("bluetooth"),
            Permission::Drives => {
                let [drives, ..] = DRIVES;
                self.has(drives) || self.everything() && !self.denied(drives)
            }
            Permission::Files => {
                if self.has("home") || self.everything() && !self.denied("home") {
                    return 2;
                }
                self.has("xdg-download")
            }
            Permission::Devices => {
                if self.devices.contains("all") {
                    return 2;
                }
                self.devices.contains("input")
            }
        })
    }
}

/// Whether what an app names as a condition is so with the Flatpak of this
/// TV (1.18).
fn met(condition: &str) -> bool {
    let (no, name) = match condition.strip_prefix('!') {
        Some(name) => (true, name),
        None => (false, condition),
    };
    let is = match name {
        "true" | "has-input-device" | "has-usb-device" | "has-wayland" => true,
        // The TV has no such portal.
        _ => false,
    };
    is != no
}

fn flatpak(app_id: &str) -> Result<Cmd> {
    if !is_valid_app_id(app_id) {
        return Err(Error::msg(format!("invalid app id {app_id:?}")));
    }
    Ok(Cmd::new("flatpak").timeout(Duration::from_secs(20)))
}

/// What the app may use. `home`: the user's.
pub fn read(r: &mut dyn Runner, home: &Path, app_id: &str) -> Result<Permissions> {
    let out = r.run(&flatpak(app_id)?.args(["info", "--show-permissions", app_id]))?;
    if !out.success() {
        return Err(Error::msg(out.failure_reason()));
    }
    let own = home.join(".local/share/flatpak/overrides").join(app_id);
    Ok(Permissions {
        changed: std::fs::read_to_string(own).is_ok_and(|t| t.contains('=')),
        ..Permissions::parse(&out.stdout)
    })
}

pub fn apply(r: &mut dyn Runner, app_id: &str, permit: Permit) -> Result<()> {
    let out = r.run(&match permit {
        Permit::Change(what, to) => change(app_id, what, to)?,
        Permit::Reset => reset(app_id)?,
    })?;
    if out.success() {
        Ok(())
    } else {
        Err(Error::msg(out.failure_reason()))
    }
}

fn change(app_id: &str, what: Permission, to: usize) -> Result<Cmd> {
    let mut options: Vec<String> = Vec::new();
    let mut add = |option: &str, values: &[&str]| {
        options.extend(values.iter().map(|v| format!("--{option}={v}")));
    };
    match (what, to) {
        (Permission::Internet, 0) => add("unshare", &["network"]),
        (Permission::Internet, _) => add("share", &["network"]),
        (Permission::Sound, 0) => add("nosocket", &["pulseaudio"]),
        (Permission::Sound, _) => add("socket", &["pulseaudio"]),
        (Permission::Bluetooth, 0) => add("disallow", &["bluetooth"]),
        (Permission::Bluetooth, _) => add("allow", &["bluetooth"]),
        (Permission::Drives, 0) => add("nofilesystem", &DRIVES),
        (Permission::Drives, _) => add("filesystem", &DRIVES),
        // `host` has the home, the drives and the system's folders in it.
        // Taking the home away leaves the others.
        (Permission::Files, 2) => add("filesystem", &["home"]),
        (Permission::Files, to) => {
            add("nofilesystem", &["home"]);
            add("nofilesystem", &FOLDERS);
            if to == 1 {
                options.retain(|o| !o.ends_with("xdg-download"));
                options.push("--filesystem=xdg-download".into());
            }
        }
        // (`all` may be how it gets to the graphics chip.)
        (Permission::Devices, 0) => {
            add("nodevice", &["all", "input"]);
            add("device", &["dri"]);
        }
        (Permission::Devices, 1) => {
            add("nodevice", &["all"]);
            add("device", &["dri", "input"]);
        }
        (Permission::Devices, _) => add("device", &["all"]),
    }
    Ok(flatpak(app_id)?
        .args(["override", "--user"])
        .args(options)
        .args([app_id]))
}

fn reset(app_id: &str) -> Result<Cmd> {
    Ok(flatpak(app_id)?.args(["override", "--user", "--reset", app_id]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Permission as P;

    const BROWSER: &str = "[Context]\n\
        shared=network;ipc;\n\
        sockets=x11;wayland;pulseaudio;fallback-x11;\n\
        devices=all;\n\
        filesystems=xdg-download;xdg-run/pipewire-0;~/.cache:create;\n\
        \n\
        [Session Bus Policy]\n\
        org.freedesktop.Notifications=talk\n\
        shared=talk\n";

    fn levels(text: &str) -> [usize; 6] {
        let p = Permissions::parse(text);
        P::ALL.map(|what| p.level(what))
    }

    #[test]
    fn what_an_app_asks_for_is_told_in_plain_words() {
        //                            net files drives devices sound bluetooth
        assert_eq!(levels(BROWSER), [1, 1, 0, 2, 1, 0]);
        assert_eq!(levels(""), [0; 6]);
        let context = |line: &str| levels(&format!("[Context]\n{line}\n"));
        assert_eq!(context("filesystems=host:ro;"), [0, 2, 1, 0, 0, 0]);
        assert_eq!(context("filesystems=home;"), [0, 2, 0, 0, 0, 0]);
        assert_eq!(
            context("filesystems=host;!home;!/run/media;xdg-download;"),
            [0, 1, 0, 0, 0, 0],
            "taken away again"
        );
        assert_eq!(context("devices=dri;input;"), [0, 0, 0, 1, 0, 0]);
        // For a Flatpak that is too old to know `input`: not this one.
        let devices = "devices=all;input;if:all:!has-input-device;";
        assert_eq!(context(devices), [0, 0, 0, 1, 0, 0]);
        assert_eq!(context("features=bluetooth;devel;"), [0, 0, 0, 0, 0, 1]);
        assert_eq!(context("sockets=!pulseaudio;"), [0; 6]);
    }

    #[test]
    fn every_choice_has_its_command() {
        let id = "org.example.App";
        let line = |what, to| {
            let cmd = change(id, what, to).unwrap().display();
            assert!(cmd.starts_with("flatpak override --user --"), "{cmd}");
            assert!(cmd.ends_with(" org.example.App"), "{cmd}");
            cmd["flatpak override --user ".len()..cmd.len() - id.len() - 1].to_string()
        };
        assert_eq!(line(P::Internet, 0), "--unshare=network");
        assert_eq!(line(P::Internet, 1), "--share=network");
        assert_eq!(
            line(P::Devices, 0),
            "--nodevice=all --nodevice=input --device=dri"
        );
        assert_eq!(
            line(P::Devices, 1),
            "--nodevice=all --device=dri --device=input"
        );
        let downloads = line(P::Files, 1);
        assert!(downloads.ends_with("--filesystem=xdg-download"));
        assert!(!downloads.contains("--nofilesystem=xdg-download"));
        assert!(downloads.starts_with("--nofilesystem=home "));
        assert!(line(P::Files, 0).contains("--nofilesystem=xdg-download"));
        for what in P::ALL {
            for to in 0..what.choices().len() {
                line(what, to);
            }
        }
        for bad in ["", "--reset", "a b"] {
            assert!(change(bad, P::Internet, 0).is_err() && reset(bad).is_err());
        }
    }
}
