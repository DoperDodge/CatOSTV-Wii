//! The shell's line to the Wii Remotes, which belong to `catostv-inputd`:
//! what the service says about them, what the settings pages ask of it, and
//! the search for a new remote.
//!
//! The service tells the shell when something changed; only then is its
//! status read again. While a page shows a remote at work the shell asks for
//! more: a request holds for a moment only, so it is repeated for as long as
//! the page is open, and the status is read as often as a screen can show it.

use catostv_core::shell::wii::{WiiInfo, WiiWatch};
use catostv_core::wiimote::config::Config;
use catostv_core::wiimote::engine::Capture;
use catostv_core::wiimote::pairing::{self, Leash, PairError, PairEvent};
use catostv_core::wiimote::status::{Control, FRAME, RENEW, Status};
use std::path::Path;
use std::time::Instant;

/// The settings, and what the service says right now.
pub fn read() -> WiiInfo {
    WiiInfo {
        status: Status::read(),
        config: Config::load(),
    }
}

#[derive(Default)]
pub struct Link {
    asked: WiiWatch,
    asked_at: Option<Instant>,
    read_at: Option<Instant>,
    /// Something changed since the last look.
    stale: bool,
    /// The remotes that were there at the last look, by address.
    known: Vec<String>,
    /// Counts the searches: what an older one still says is not news.
    searches: u64,
    leash: Option<Leash>,
}

impl Link {
    /// `ShellCommand::WiiChanged` arrived. They pile up while an app is in
    /// front (the shell's loop rests then), so this only makes a note.
    pub fn changed(&mut self) {
        self.stale = true;
    }

    /// Look again if something changed. True when a remote came or went,
    /// also when [`follow`](Self::follow) was the first to read it.
    pub fn catch_up(&mut self, info: &mut WiiInfo) -> bool {
        if std::mem::take(&mut self.stale) {
            *info = read();
        }
        let remotes = info.status.iter().flat_map(|s| &s.remotes);
        let there = remotes.map(|r| &r.address);
        if there.clone().eq(&self.known) {
            return false;
        }
        self.known = there.cloned().collect();
        true
    }

    /// Ask the service for what the open page needs. Call it every frame; it
    /// sends no more than it has to.
    pub fn watch(&mut self, want: WiiWatch, now: Instant) {
        for c in self.asks(want, now) {
            // Without the service there is nobody to ask, and the page says
            // that it isn't running.
            let _ = c.send();
        }
    }

    fn asks(&mut self, want: WiiWatch, now: Instant) -> Vec<Control> {
        let mut out = Vec::new();
        let listens = |w: WiiWatch| matches!(w, WiiWatch::Buttons | WiiWatch::Test);
        if listens(self.asked) && !listens(want) {
            // The buttons work again at once.
            out.push(Control::Capture(Capture::Off));
        }
        let due = self
            .asked_at
            .is_none_or(|t| now.saturating_duration_since(t) >= RENEW);
        if due || self.asked != want {
            self.asked_at = Some(now);
            out.extend(match want {
                WiiWatch::Off => None,
                WiiWatch::Live => Some(Control::Watch),
                WiiWatch::Buttons => Some(Control::Capture(Capture::Buttons)),
                WiiWatch::Test => Some(Control::Capture(Capture::Test)),
            });
        }
        self.asked = want;
        out
    }

    /// While a page shows a remote at work: read the status, as often as the
    /// service writes it. True when it was read.
    pub fn follow(&mut self, info: &mut WiiInfo, now: Instant) -> bool {
        if self.asked == WiiWatch::Off
            || self
                .read_at
                .is_some_and(|t| now.saturating_duration_since(t) < FRAME)
        {
            return false;
        }
        self.read_at = Some(now);
        info.status = Status::read();
        true
    }

    /// Look for a remote in pairing mode; `report` gets the number of the
    /// search with everything it says.
    pub fn search(&mut self, report: impl Fn(u64, PairEvent) + Send + 'static) {
        self.search_with(Path::new(pairing::HELPER), report);
    }

    fn search_with(&mut self, helper: &Path, report: impl Fn(u64, PairEvent) + Send + 'static) {
        self.stop_search();
        self.searches += 1;
        let n = self.searches;
        let gone = PairEvent::Failed(PairError::Service);
        match pairing::start(helper, pairing::SEARCH_SECS) {
            Ok((search, leash)) => {
                self.leash = Some(leash);
                std::thread::spawn(move || {
                    if !search.follow(|event| report(n, event)) {
                        report(n, gone);
                    }
                });
            }
            Err(e) => {
                eprintln!("catostv: {e}");
                report(n, gone);
            }
        }
    }

    /// Nobody waits for a remote any more. Bluetooth stops looking with it.
    pub fn stop_search(&mut self) {
        self.leash = None;
    }

    /// Whether something the search `n` said is still of interest.
    pub fn is_current(&self, n: u64) -> bool {
        n == self.searches
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_page_asks_again_and_again_and_no_more_than_needed() {
        let mut l = Link::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert_eq!(l.asks(WiiWatch::Off, at(0)), vec![]);
        // At once, then only in time to be renewed.
        assert_eq!(l.asks(WiiWatch::Live, at(10)), vec![Control::Watch]);
        assert_eq!(l.asks(WiiWatch::Live, at(26)), vec![]);
        assert_eq!(l.asks(WiiWatch::Live, at(409)), vec![]);
        assert_eq!(l.asks(WiiWatch::Live, at(410)), vec![Control::Watch]);
        // From one kind to the next without a gap …
        assert_eq!(
            l.asks(WiiWatch::Buttons, at(420)),
            vec![Control::Capture(Capture::Buttons)]
        );
        assert_eq!(
            l.asks(WiiWatch::Test, at(430)),
            vec![Control::Capture(Capture::Test)]
        );
        // … and the buttons are given back at once, once.
        assert_eq!(
            l.asks(WiiWatch::Live, at(440)),
            vec![Control::Capture(Capture::Off), Control::Watch]
        );
        l.asks(WiiWatch::Test, at(450));
        assert_eq!(
            l.asks(WiiWatch::Off, at(460)),
            vec![Control::Capture(Capture::Off)]
        );
        assert_eq!(l.asks(WiiWatch::Off, at(2000)), vec![]);
    }

    #[test]
    fn a_remote_that_came_or_went_is_news_whoever_reads_it_first() {
        use catostv_core::wiimote::status::Remote;
        let mut l = Link::default();
        let mut info = WiiInfo::default();
        assert!(!l.catch_up(&mut info));
        // The open page read the status before the message came.
        let there = Status {
            remotes: vec![Remote {
                address: "00:1f:32:aa:bb:cc".into(),
                ..Remote::default()
            }],
            ..Status::default()
        };
        info.status = Some(there.clone());
        assert!(l.catch_up(&mut info));
        assert!(!l.catch_up(&mut info));
        info.status = Some(Status::default());
        assert!(l.catch_up(&mut info));
        // The service ended: nobody knows, and nothing new.
        info.status = None;
        assert!(!l.catch_up(&mut info));
    }

    #[test]
    fn a_search_that_cannot_run_says_so() {
        let mut l = Link::default();
        let (tx, rx) = mpsc::channel();
        let report = move |n, event| {
            let _ = tx.send((n, event));
        };
        let gone = PairEvent::Failed(PairError::Service);
        // No helper.
        l.search_with(Path::new("/nonexistent/wii-pair"), report.clone());
        assert_eq!(rx.recv(), Ok((1, gone.clone())));
        // One that ends without a word.
        l.search_with(Path::new("/bin/true"), report);
        let wait = Duration::from_secs(10);
        assert_eq!(rx.recv_timeout(wait), Ok((2, gone)));
        assert!(l.is_current(2) && !l.is_current(1));
    }
}
