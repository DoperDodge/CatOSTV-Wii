//! The state of the Wii Remotes in words, for `catostv-diag wiimote`: what an
//! issue about them has to say. No Bluetooth addresses, and no names the
//! user gave.

use super::config::Config;
use super::device::{Extension, Kind};
use super::status::{Remote, Status};
use crate::bluetooth::{BluetoothStatus, Device};

/// What the report is about.
pub struct Facts<'a> {
    /// `None`: no service was seen from here.
    pub status: Option<&'a Status>,
    pub config: &'a Config,
    pub bluetooth: BluetoothStatus,
    /// How many Bluetooth adapters there are.
    pub adapters: usize,
    /// The Bluetooth devices this TV knows.
    pub known: &'a [Device],
    /// The kernel can drive a Wii Remote ([`super::parts::driver`]).
    pub driver: bool,
    /// The rule that lets CatosTV switch the four lights is there.
    pub lights_rule: bool,
}

fn yes_no(v: bool) -> &'static str {
    if v { "yes" } else { "no" }
}

pub fn report(f: &Facts) -> String {
    let bluetooth = match (f.bluetooth.available, f.bluetooth.powered) {
        (false, _) => "no adapter, or its service isn't running",
        (true, true) => "on",
        (true, false) => "off",
    };
    let bluetooth = match f.adapters {
        0 | 1 => bluetooth.to_string(),
        n => format!("{bluetooth}, {n} adapters"),
    };
    let known = [Kind::Remote, Kind::RemotePlus].map(|kind| {
        let same = |d: &&Device| Kind::of(&d.name) == Some(kind);
        format!("{} {}", f.known.iter().filter(same).count(), kind.label())
    });
    let service = match f.status {
        Some(s) => format!(
            "running, sends keys: {}, moves the pointer: {}",
            yes_no(s.keys),
            yes_no(s.pointer)
        ),
        None => "not seen (run this as the TV account, without sudo)".into(),
    };
    let rows = [
        ("Bluetooth", bluetooth),
        ("Driver", if f.driver { "found" } else { "missing" }.into()),
        (
            "Lights",
            if f.lights_rule {
                "rule found"
            } else {
                "rule missing"
            }
            .into(),
        ),
        ("Known", known.join(", ")),
        ("Service", service),
    ];
    let mut s = lines(&rows);
    let remotes = f.status.map_or(&[][..], |s| &s.remotes);
    if remotes.is_empty() {
        s += "\nNo Wii Remote is connected.\n";
    }
    for r in remotes {
        s += &format!(
            "\nPlayer {}: {} ({})\n",
            r.id,
            r.kind.label(),
            r.kind.revision()
        );
        s += &lines(&remote(r, f.config));
    }
    s += "\nSettings\n";
    s + &lines(&settings(f.config))
}

fn lines(rows: &[(&str, String)]) -> String {
    rows.iter()
        .map(|(name, text)| format!("  {name:<10} {text}\n"))
        .collect()
}

fn remote(r: &Remote, config: &Config) -> Vec<(&'static str, String)> {
    let plug = match r.extension {
        Extension::None => "nothing",
        e => e.label(),
    };
    let hand = match (r.owner, r.source) {
        (true, Some(s)) => format!("moved by this one ({})", s.name()),
        (true, None) => "resting".into(),
        (false, _) => "another remote's".into(),
    };
    vec![
        (
            "Battery",
            match r.battery {
                Some(b) => format!("{b} of 4"),
                None if r.battery_awaited => "not asked yet".into(),
                None => "not reported".into(),
            },
        ),
        ("Plugged in", plug.into()),
        ("MotionPlus", yes_no(r.motionplus).into()),
        (
            "Infrared",
            format!("{}, lights seen: {}", r.infrared().label(), r.dots.len()),
        ),
        ("Hand", hand),
        ("Buttons", buttons(config, &r.profile)),
        ("Can rumble", yes_no(r.rumble).into()),
        ("Can light", yes_no(r.lights).into()),
    ]
}

/// A shipped set by its name; what a user's own is called is theirs.
fn buttons(config: &Config, id: &str) -> String {
    match config.get(id) {
        Some(p) if p.builtin().is_some() && p.is_changed() => format!("{}, changed", p.name),
        Some(p) if p.builtin().is_some() => p.name.clone(),
        Some(p) => format!("own set, {} controls", p.bindings.len()),
        None => "unknown".into(),
    }
}

fn settings(c: &Config) -> Vec<(&'static str, String)> {
    let p = &c.pointer;
    let own = c.profiles.iter().filter(|p| p.builtin().is_none()).count();
    let off = match c.off_after {
        0 => "never".into(),
        m => format!("after {m} minutes"),
    };
    vec![
        (
            "Buttons",
            format!(
                "{}; own sets: {own}; apps with their own choice: {}",
                buttons(c, &c.profile),
                c.apps.len()
            ),
        ),
        (
            "Pointer",
            format!(
                "{}, sensor bar {}, {}, turning without the bar: {}",
                if p.enabled { "on" } else { "off" },
                p.bar.name(),
                if p.bounds.is_some() {
                    "calibrated"
                } else {
                    "not calibrated"
                },
                yes_no(p.motion)
            ),
        ),
        (
            "Feel",
            format!(
                "sensitivity {}, smoothing {}, jitter {}, dead zone {}, acceleration {}",
                p.sensitivity, p.smoothing, p.jitter, p.dead_zone, p.acceleration
            ),
        ),
        ("In apps", p.look.label().into()),
        ("Turns off", off),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiimote::pointer::Source;
    use crate::wiimote::status::CameraState;

    const ADDRESS: &str = "00:1f:c5:12:34:56";

    fn device(name: &str) -> Device {
        Device {
            address: ADDRESS.into(),
            name: name.into(),
        }
    }

    fn status() -> Status {
        Status {
            pid: 1,
            driver: true,
            pointer: true,
            keys: true,
            remotes: vec![
                Remote {
                    kind: Kind::RemotePlus,
                    address: ADDRESS.into(),
                    battery: Some(3),
                    extension: Extension::Nunchuk,
                    motionplus: true,
                    camera: CameraState::On,
                    dots: vec![(300, 400), (700, 400)],
                    bar: true,
                    source: Some(Source::Infrared),
                    owner: true,
                    rumble: true,
                    lights: true,
                    ..Remote::default()
                },
                Remote {
                    id: 2,
                    address: ADDRESS.into(),
                    camera: CameraState::On,
                    // It aims, but the first one has the hand.
                    source: Some(Source::Tilt),
                    profile: "mine".into(),
                    ..Remote::default()
                },
            ],
        }
    }

    #[test]
    fn everything_an_issue_needs() {
        let mut config = Config::default();
        config.duplicate("standard", "Anna's buttons").unwrap();
        config.get_mut("tv").unwrap().bindings.pop();
        let own = config.profiles.last().unwrap().id.clone();
        config.apps.insert("secret-app".into(), own.clone());
        let mut status = status();
        status.remotes[1].profile = own;
        status.remotes.push(Remote {
            id: 3,
            battery_awaited: true,
            profile: "tv".into(),
            ..Remote::default()
        });
        let known = [
            device("Nintendo RVL-CNT-01-TR"),
            device("Nintendo RVL-CNT-01"),
            device("Nintendo RVL-CNT-01"),
            device("Anna's phone"),
        ];
        let text = report(&Facts {
            status: Some(&status),
            config: &config,
            bluetooth: BluetoothStatus {
                available: true,
                powered: true,
            },
            adapters: 2,
            known: &known,
            driver: true,
            lights_rule: true,
        });
        for part in [
            "  Bluetooth  on, 2 adapters\n  Driver     found\n  Lights     rule found\n",
            "  Known      2 Wii Remote, 1 Wii Remote Plus\n",
            "  Service    running, sends keys: yes, moves the pointer: yes\n",
            "\nPlayer 1: Wii Remote Plus (RVL-CNT-01-TR)\n  Battery    3 of 4\n  \
             Plugged in Nunchuk\n  MotionPlus yes\n  \
             Infrared   IR signal detected, lights seen: 2\n  \
             Hand       moved by this one (infrared)\n  Buttons    CatosTV\n  \
             Can rumble yes\n  Can light  yes\n",
            "\nPlayer 2: Wii Remote (RVL-CNT-01)\n  Battery    not reported\n  \
             Plugged in nothing\n  MotionPlus no\n  \
             Infrared   No IR signal detected, lights seen: 0\n  \
             Hand       another remote's\n  Buttons    own set, ",
            "\nPlayer 3: Wii Remote (RVL-CNT-01)\n  Battery    not asked yet\n",
            "  Buttons    TV navigation, changed\n",
            "\nSettings\n  Buttons    CatosTV; own sets: 1; apps with their own choice: 1\n  \
             Pointer    on, sensor bar below, not calibrated, turning without the bar: no\n",
            "  In apps    With a Wii Remote\n  Turns off  after 15 minutes\n",
        ] {
            assert!(text.contains(part), "missing: {part}\nin: {text}");
        }
        // Whose remotes and what for is nobody's business.
        for secret in [ADDRESS, "1f:c5", "Anna", "secret-app"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        assert!(!text.contains("No Wii Remote is connected"));
        // The bar itself can't be seen, only its light.
        assert!(!text.contains("bar connected") && !text.contains("bar detected"));
    }

    #[test]
    fn a_tv_without_any_of_it() {
        let text = report(&Facts {
            status: None,
            config: &Config::default(),
            bluetooth: BluetoothStatus::default(),
            adapters: 0,
            known: &[],
            driver: false,
            lights_rule: false,
        });
        for part in [
            "Bluetooth  no adapter, or its service isn't running\n",
            "Driver     missing\n",
            "Lights     rule missing\n",
            "Known      0 Wii Remote, 0 Wii Remote Plus\n",
            "Service    not seen (run this as the TV account, without sudo)\n",
            "\nNo Wii Remote is connected.\n",
        ] {
            assert!(text.contains(part), "missing: {part}\nin: {text}");
        }
    }

    #[test]
    fn bluetooth_that_is_switched_off_is_not_a_missing_adapter() {
        let text = report(&Facts {
            status: None,
            config: &Config::default(),
            bluetooth: BluetoothStatus {
                available: true,
                powered: false,
            },
            adapters: 1,
            known: &[],
            driver: true,
            lights_rule: true,
        });
        assert!(text.starts_with("  Bluetooth  off\n"), "{text}");
    }
}
