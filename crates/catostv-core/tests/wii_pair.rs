//! `wii-pair` against a stand-in for BlueZ (`fake/bluez.py`) on a private
//! D-Bus. Needs `dbus-daemon` and Python with GObject bindings, both part of
//! CatosTV and of CI; without them the test says so and passes.

use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn repo(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

fn python() -> Option<&'static str> {
    ["/usr/bin/python3", "/usr/bin/python3.12", "python3"]
        .into_iter()
        .find(|p| {
            Command::new(p)
                .args(["-I", "-c", "from gi.repository import Gio, GLib"])
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
}

struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn first_line(child: &mut Child) -> (String, BufReader<std::process::ChildStdout>) {
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    (line.trim().to_string(), out)
}

struct Outcome {
    /// What the helper said.
    said: Vec<String>,
    code: Option<i32>,
    /// What it asked BlueZ for.
    asked: Vec<String>,
    took: Duration,
}

/// Run the helper. `closed_after`: the dialog is closed then.
fn run(python: &str, scenario: &str, closed_after: Option<Duration>) -> Outcome {
    let mut bus = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (address, _bus_out) = first_line(&mut bus);
    let _bus = Killed(bus);
    let mut fake = Command::new(python)
        .arg("-I")
        .arg(repo("crates/catostv-core/tests/fake/bluez.py"))
        .arg(scenario)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &address)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (ready, mut fake_out) = first_line(&mut fake);
    assert_eq!(ready, "ready", "{scenario}");
    let fake = Killed(fake);

    let began = Instant::now();
    let mut helper = Command::new(python)
        .arg("-I")
        .arg(repo("target-root/usr/local/lib/catostv/wii-pair"))
        .arg(match scenario {
            "joystick" | "next-round" => "20",
            _ => "5",
        })
        .env("DBUS_SYSTEM_BUS_ADDRESS", &address)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let dialog = helper.stdin.take();
    if let Some(after) = closed_after {
        std::thread::sleep(after);
        drop(dialog);
    } else {
        // The dialog stays open: hold on to it until the helper is done.
        std::mem::forget(dialog);
    }
    let mut said = String::new();
    helper
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    let code = helper.wait().unwrap().code();
    let took = began.elapsed();
    drop(fake);
    let mut asked = String::new();
    fake_out.read_to_string(&mut asked).unwrap();
    let lines = |s: &str| s.lines().map(str::to_string).collect::<Vec<_>>();
    Outcome {
        said: lines(&said),
        code,
        asked: lines(&asked),
        took,
    }
}

const SEARCH: [&str; 2] = [
    "SetDiscoveryFilter [('Transport', 'bredr')]",
    "StartDiscovery",
];
const DEVICE: &str = "dev_00_1F_32_AA_BB_CC";

#[test]
fn wii_pair_finds_pairs_and_connects() {
    let Some(python) = python() else {
        eprintln!("skipped: no Python with GObject bindings");
        return;
    };
    if Command::new("dbus-daemon")
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_err()
    {
        eprintln!("skipped: no dbus-daemon");
        return;
    }
    // Every scenario waits for something; they wait side by side.
    std::thread::scope(|s| {
        let connected = |scenario: &'static str, asked: Vec<String>| {
            s.spawn(move || {
                let o = run(python, scenario, None);
                assert_eq!(
                    o.said,
                    ["found", "connected 00:1F:32:AA:BB:CC"],
                    "{scenario}"
                );
                assert_eq!(o.code, Some(0), "{scenario}");
                assert_eq!(o.asked, asked, "{scenario}");
            });
        };
        // It is trusted once it has said its name, which comes while the
        // first pairing is under way.
        let calls = |before: &[&str], pairs: usize, connects: usize| -> Vec<String> {
            let mut v: Vec<String> = SEARCH.iter().chain(before).map(|s| s.to_string()).collect();
            v.push(format!("Pair {DEVICE}"));
            v.push("Set Trusted True".into());
            v.extend(vec![format!("Pair {DEVICE}"); pairs - 1]);
            v.push("StopDiscovery".into());
            v.extend(vec![format!("Connect {DEVICE}"); connects]);
            v
        };
        // The speaker found first is left alone. A Wii Remote is known by
        // the kind of device it is, long before the search has its name.
        connected("new", calls(&[], 1, 1));
        connected("plus", calls(&[], 1, 1));
        connected("pairs-late", calls(&[], 2, 1));
        connected("connects-late", calls(&[], 1, 3));
        // Or by its name, if that is what comes first.
        let mut named = calls(&[], 1, 1);
        named.swap(2, 3);
        connected("named", named);
        // An old pairing is void once the remote is in pairing mode again.
        // The search that is under way does not find it a second time.
        let again = ["StopDiscovery", "StartDiscovery"];
        let forget = format!("RemoveDevice /org/bluez/hci0/{DEVICE}");
        connected("known", calls(&[&[&*forget], &again[..]].concat(), 1, 1));
        // SYNC was pressed when a round of the search was over: the next one
        // starts at once.
        connected("next-round", calls(&again, 1, 1));
        // Another joystick in pairing mode: never trusted, not kept, not
        // asked again, and no reason to stop looking.
        const JOYSTICK: &str = "dev_66_55_44_33_22_11";
        let pair = format!("Pair {JOYSTICK}");
        let forget = format!("RemoveDevice /org/bluez/hci0/{JOYSTICK}");
        let once = [&[&*pair, &*forget], &again[..]].concat();
        connected("joystick-refuses", calls(&once, 1, 1));
        // (That one shows up a round later still.)
        connected("joystick", calls(&[&once[..], &again].concat(), 1, 1));
        // Every adapter that is on searches, and ends its search.
        let on_second = |calls: &[&str]| calls.iter().map(|c| format!("{c} on hci1")).collect();
        let second: Vec<String> = on_second(&SEARCH);
        let mut both = calls(&[], 1, 1);
        both.splice(2..2, second);
        let stop = both.len() - 1;
        both.insert(stop, "StopDiscovery on hci1".into());
        connected("second-adapter", both.clone());
        // One that can't search doesn't keep the other from it.
        both.retain(|c| c != "StopDiscovery");
        connected("first-fails", both);
        let mut only: Vec<String> = calls(&[], 1, 1);
        for call in only.iter_mut().filter(|c| c.contains("Discovery")) {
            call.push_str(" on hci1");
        }
        connected("first-is-off", only);
        // Out of reach before it could say its name: the next answer counts.
        connected("away", calls(&[&format!("Pair {DEVICE}")], 1, 1));

        let failed = |scenario: &'static str, said: &'static [&'static str]| {
            s.spawn(move || {
                let o = run(python, scenario, None);
                assert_eq!(o.said, said, "{scenario}");
                assert_eq!(o.code, Some(1), "{scenario}");
                o
            })
        };
        failed("no-service", &["failed service"]);
        failed("no-adapter", &["failed no-adapter"]);
        failed("off", &["failed off"]);
        failed("not-ready", &["failed off"]);
        let refuses = failed("refuses", &["found", "failed refused"]);
        failed("never-connects", &["found", "failed no-connection"]);
        // Nobody answers, or only a remote that is being used right now.
        let nobody = failed("nobody", &["failed not-found"]);
        let in_use = failed("in-use", &["failed not-found"]);
        for o in [nobody, in_use] {
            let o = o.join().unwrap();
            assert_eq!(o.asked, SEARCH);
            assert!(o.took >= Duration::from_secs(5), "{:?}", o.took);
        }

        // BlueZ would keep a trusted device in its list, paired or not.
        let gone = format!("RemoveDevice /org/bluez/hci0/{DEVICE}");
        let o = refuses.join().unwrap();
        assert_eq!(o.asked.last(), Some(&gone), "{:?}", o.asked);

        // The dialog is closed: the helper ends long before its time is up,
        // and a pairing under way leaves nothing behind. One that is done
        // stays.
        for (scenario, said, forgets) in [
            ("nobody", &[][..], false),
            ("hangs", &["found"], true),
            ("never-connects", &["found"], false),
        ] {
            let gone = gone.clone();
            s.spawn(move || {
                let o = run(python, scenario, Some(Duration::from_millis(1500)));
                assert_eq!(o.said, said, "{scenario}");
                assert!(o.took < Duration::from_secs(4), "{scenario}: {:?}", o.took);
                assert_eq!(
                    o.asked.contains(&gone),
                    forgets,
                    "{scenario}: {:?}",
                    o.asked
                );
            });
        }
    });
}
