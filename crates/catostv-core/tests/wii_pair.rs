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
        .arg("5")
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
        let calls = |before: &[&str], pairs: usize, connects: usize| -> Vec<String> {
            let mut v: Vec<String> = SEARCH.iter().chain(before).map(|s| s.to_string()).collect();
            v.push("Set Trusted True".into());
            v.extend(vec![format!("Pair {DEVICE}"); pairs]);
            v.push("StopDiscovery".into());
            v.extend(vec![format!("Connect {DEVICE}"); connects]);
            v
        };
        // The speaker found first is left alone; the name comes later.
        connected("new", calls(&[], 1, 1));
        connected("pairs-late", calls(&[], 2, 1));
        connected("connects-late", calls(&[], 1, 3));
        // An old pairing is void once the remote is in pairing mode again.
        let forget = format!("RemoveDevice /org/bluez/hci0/{DEVICE}");
        connected("known", calls(&[&forget], 1, 1));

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
        failed("refuses", &["found", "failed refused"]);
        failed("never-connects", &["found", "failed no-connection"]);
        // Nobody answers, or only a remote that is being used right now.
        let nobody = failed("nobody", &["failed not-found"]);
        let in_use = failed("in-use", &["failed not-found"]);
        for o in [nobody, in_use] {
            let o = o.join().unwrap();
            assert_eq!(o.asked, SEARCH);
            assert!(o.took >= Duration::from_secs(5), "{:?}", o.took);
        }

        // The dialog is closed: the search ends long before its time is up
        // and says nothing.
        s.spawn(move || {
            let o = run(python, "nobody", Some(Duration::from_millis(1500)));
            assert!(o.said.is_empty(), "{:?}", o.said);
            assert!(o.took < Duration::from_secs(5), "{:?}", o.took);
        });
    });
}
