//! Connecting a new remote: the search helper and what it reports.
//!
//! `wii-pair` (in `target-root`) talks to BlueZ over D-Bus. It runs for as
//! long as the "Connect a Wii Remote" dialog is open: closing its stdin ends
//! it, and BlueZ then ends the search with it.

use crate::error::{Error, Result};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};

/// Installed from `target-root/usr/local/lib/catostv`.
pub const HELPER: &str = "/usr/local/lib/catostv/wii-pair";

/// How long one search lasts. A remote answers for 20 s after SYNC was
/// pressed; this leaves time to open its battery cover first.
pub const SEARCH_SECS: u32 = 45;

/// Why it did not work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairError {
    /// BlueZ (or the helper) isn't there.
    Service,
    NoAdapter,
    /// Bluetooth is off.
    Off,
    NotFound,
    /// It was found, but the pairing failed.
    Refused,
    /// Paired, but it did not connect.
    NoConnection,
    /// Connected, but the kernel made no input device of it.
    NoDriver,
}

impl PairError {
    pub const ALL: [PairError; 7] = [
        Self::Service,
        Self::NoAdapter,
        Self::Off,
        Self::NotFound,
        Self::Refused,
        Self::NoConnection,
        Self::NoDriver,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Service => "service",
            Self::NoAdapter => "no-adapter",
            Self::Off => "off",
            Self::NotFound => "not-found",
            Self::Refused => "refused",
            Self::NoConnection => "no-connection",
            Self::NoDriver => "no-driver",
        }
    }

    /// What happened, and what to do now.
    pub fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::Service => ("Bluetooth isn't running", "Restart the TV and try again."),
            Self::NoAdapter => (
                "No Bluetooth adapter found",
                "Plug in a Bluetooth adapter that supports Bluetooth Classic.",
            ),
            Self::Off => ("Bluetooth is off", "Turn it on in Settings → Bluetooth."),
            Self::NotFound => (
                "No Wii Remote found",
                "Start again, then press the red SYNC button. Holding 1 and 2 doesn't work here.",
            ),
            Self::Refused => (
                "The remote didn't accept the connection",
                "Press SYNC again and stay close to the TV. Weak batteries can cause this too.",
            ),
            Self::NoConnection => (
                "Paired, but it didn't connect",
                "Press any button on the remote. If nothing happens, start again.",
            ),
            Self::NoDriver => (
                "Connected, but the TV can't use it",
                "The kernel's driver for Wii Remotes (hid-wiimote) didn't start. Copies of the remote often don't work.",
            ),
        }
    }
}

/// One line of the helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairEvent {
    /// A remote answered; it is being connected.
    Found,
    /// Paired and connected: its Bluetooth address.
    Connected(String),
    Failed(PairError),
}

impl PairEvent {
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        if line == "found" {
            Some(Self::Found)
        } else if let Some(mac) = line.strip_prefix("connected ") {
            crate::bluetooth::is_valid_mac(mac).then(|| Self::Connected(mac.to_ascii_uppercase()))
        } else {
            let why = line.strip_prefix("failed ")?;
            PairError::ALL
                .into_iter()
                .find(|e| e.name() == why)
                .map(Self::Failed)
        }
    }

    /// Nothing comes after it.
    pub fn is_last(&self) -> bool {
        !matches!(self, Self::Found)
    }
}

/// A running search. It ends when its [`Leash`] is dropped.
#[derive(Debug)]
pub struct Search {
    child: std::process::Child,
    out: BufReader<ChildStdout>,
}

/// Keeps a [`Search`] going; dropping it stops the helper.
#[derive(Debug)]
pub struct Leash(#[allow(dead_code)] ChildStdin);

/// Start looking for a remote in pairing mode.
pub fn start(helper: &Path, secs: u32) -> Result<(Search, Leash)> {
    start_command(Command::new(helper).arg(secs.to_string()))
}

fn start_command(cmd: &mut Command) -> Result<(Search, Leash)> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Error::msg(format!("wii-pair: {e}")))?;
    match (child.stdin.take(), child.stdout.take()) {
        (Some(stdin), Some(out)) => Ok((
            Search {
                child,
                out: BufReader::new(out),
            },
            Leash(stdin),
        )),
        _ => Err(Error::msg("wii-pair: no pipes")),
    }
}

impl Search {
    /// Tell `report` about everything until it is over. A helper that ends
    /// without a word (it was stopped, or could not run) reports nothing;
    /// the return value says whether there was a last word.
    pub fn follow(mut self, mut report: impl FnMut(PairEvent)) -> bool {
        let mut line = String::new();
        let mut finished = false;
        while !finished {
            line.clear();
            match self.out.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            if let Some(event) = PairEvent::parse(&line) {
                finished = event.is_last();
                report(event);
            }
        }
        // It has said everything (or its pipe is closed): it is on its way
        // out, or stuck; either way nobody waits for it.
        let _ = self.child.kill();
        let _ = self.child.wait();
        finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_lines() {
        let mac = "00:1F:32:AA:BB:CC";
        assert_eq!(PairEvent::parse("found\n"), Some(PairEvent::Found));
        assert_eq!(
            PairEvent::parse("connected 00:1f:32:aa:bb:cc"),
            Some(PairEvent::Connected(mac.into()))
        );
        for e in PairError::ALL {
            assert_eq!(
                PairEvent::parse(&format!("failed {}", e.name())),
                Some(PairEvent::Failed(e))
            );
            assert!(!e.text().0.is_empty() && !e.text().1.is_empty());
        }
        for bad in ["", "connected", "connected nonsense", "failed", "failed x"] {
            assert_eq!(PairEvent::parse(bad), None, "{bad:?}");
        }
        assert!(!PairEvent::Found.is_last());
        assert!(PairEvent::Connected(mac.into()).is_last());
    }

    fn sh(script: &str) -> (Search, Leash) {
        start_command(Command::new("sh").args(["-c", script])).unwrap()
    }

    #[test]
    fn a_search_reports_until_its_last_word() {
        let (search, _leash) = sh("echo noise; echo found; echo failed refused; echo found");
        let mut got = Vec::new();
        assert!(search.follow(|e| got.push(e)));
        assert_eq!(
            got,
            [PairEvent::Found, PairEvent::Failed(PairError::Refused)]
        );
    }

    #[test]
    fn dropping_the_leash_ends_the_search() {
        // Like the helper: it lives as long as its stdin.
        let (search, leash) = sh("cat >/dev/null");
        let waiting = std::thread::spawn(move || search.follow(|_| panic!("nothing to report")));
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!waiting.is_finished());
        drop(leash);
        assert!(!waiting.join().unwrap(), "there was no last word");
    }

    #[test]
    fn a_missing_helper_is_an_error() {
        assert!(start(Path::new("/nonexistent/wii-pair"), 5).is_err());
    }

    /// The names the helper looks for are the ones the driver knows, and it
    /// reports only what [`PairEvent`] understands.
    #[test]
    fn the_helper_and_this_module_agree() {
        let script = include_str!("../../../../target-root/usr/local/lib/catostv/wii-pair");
        assert!(script.starts_with("#!/usr/bin/python3 -I\n"));
        let names = script
            .lines()
            .find_map(|l| l.strip_prefix("NAMES = ("))
            .unwrap();
        let names: Vec<&str> = names
            .trim_end_matches(')')
            .split(", ")
            .map(|n| n.trim_matches('"'))
            .collect();
        assert_eq!(names.len(), 2);
        for n in names {
            assert!(super::super::device::is_remote_name(n), "{n}");
        }
        for part in script.split("Failed(").skip(1) {
            // `Failed("off" if … else "service")` has two of them.
            for (i, word) in part.split(')').next().unwrap().split('"').enumerate() {
                if i % 2 == 1 && word != "NotReady" {
                    assert!(
                        PairError::ALL.iter().any(|e| e.name() == word),
                        "failed {word}"
                    );
                }
            }
        }
    }
}
