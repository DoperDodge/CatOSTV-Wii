//! Records of tests: what happened when somebody watched a service on a real
//! TV. How well a way to watch works is worked out from these files and from
//! nothing else.
//!
//! One file per test, `key = value` lines. `catostv-diag service-test
//! <service> <way>` prints one with everything this TV knows filled in; the
//! tester adds the results. Two places are read:
//!
//! * `~/.config/catostv/service-tests/*.conf`: tests on this very TV, which
//!   count first;
//! * `/usr/local/share/catostv/service-tests/*.conf`: tests that ship with
//!   CatosTV (`target-root/…` in the repository).
//!
//! ```text
//! service = twitch
//! way = website
//! date = 2027-01-03
//! runtime = Firefox 162.0.2
//! plays = pass
//! subtitles = not offered
//! ```
//!
//! The files are public in the end, so nothing personal belongs in them. The
//! reader takes only the lines it knows and refuses values that look like an
//! e-mail address or a link with something behind the `?`.

use super::{Status, Way};
use crate::error::{Error, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The records CatosTV ships.
pub const SHIPPED_DIR: &str = "/usr/local/share/catostv/service-tests";
/// The records of this TV, below the home directory.
pub const OWN_DIR_REL: &str = ".config/catostv/service-tests";
/// Longer files are not records.
const MAX_BYTES: u64 = 16 * 1024;

/// What has to be tried before a way to watch counts as verified, in order
/// (the plan's compatibility rubric, 7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Official,
    Opens,
    SignIn,
    Plays,
    Controls,
    Subtitles,
    Remote,
    Quality,
    Repeat,
}

impl Step {
    pub const ALL: [Self; 9] = [
        Self::Official,
        Self::Opens,
        Self::SignIn,
        Self::Plays,
        Self::Controls,
        Self::Subtitles,
        Self::Remote,
        Self::Quality,
        Self::Repeat,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Opens => "opens",
            Self::SignIn => "sign_in",
            Self::Plays => "plays",
            Self::Controls => "controls",
            Self::Subtitles => "subtitles",
            Self::Remote => "remote",
            Self::Quality => "quality",
            Self::Repeat => "repeat",
        }
    }

    /// What passes the step, for whoever fills in a record.
    pub fn means(self) -> &'static str {
        match self {
            Self::Official => "the app or page came from its official channel",
            Self::Opens => "it opens and can be used on a TV",
            Self::SignIn => "signing in works the way the service intends",
            Self::Plays => "a protected title plays with steady picture and sound",
            Self::Controls => "pause, resume, seek and leaving work",
            Self::Subtitles => "subtitles and audio tracks can be chosen",
            Self::Remote => {
                "the Wii Remote's buttons work, and its pointer where the app takes one"
            }
            Self::Quality => "resolution, HDR and codec were measured, not guessed",
            Self::Repeat => "all of it again after a clean start",
        }
    }

    /// May a service have nothing to try here?
    fn optional(self) -> bool {
        self == Self::Subtitles
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    /// The service has no such thing.
    NotOffered,
}

impl Outcome {
    fn parse(v: &str) -> Option<Self> {
        match v {
            "pass" => Some(Self::Pass),
            "fail" => Some(Self::Fail),
            "not offered" => Some(Self::NotOffered),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::NotOffered => "not offered",
        }
    }
}

/// One thing a record says about the test: key, what belongs there, and
/// whether a verified way needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub key: &'static str,
    pub hint: &'static str,
    pub needed: bool,
}

const fn f(key: &'static str, hint: &'static str, needed: bool) -> Field {
    Field { key, hint, needed }
}

/// The plan's service matrix (9.4) and catalog fields (7.1).
pub const FIELDS: [Field; 20] = [
    f("date", "YYYY-MM-DD", true),
    f("region", "country", true),
    f("device", "make and model of the computer", true),
    f("cpu", "", true),
    f("gpu", "graphics and driver", true),
    f("display", "connection and mode", true),
    f("os", "CatosTV version and commit", true),
    f("runtime", "Firefox or Android version", true),
    f("app", "version of the app, or: website", true),
    f("plan", "the kind of account, never whose", true),
    f("source", "where the app came from", true),
    f("minutes", "how long it played", true),
    f("codec", "", true),
    f("resolution", "of the video, measured", true),
    f("hdr", "yes or no", true),
    f("dropped_frames", "", false),
    f("audio", "codec and channels", true),
    f("captions", "languages tried", false),
    f("wii_remote", "what was tried", true),
    f("error", "the exact words, if something failed", false),
];

/// One finished test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    /// A [`super::Provider::id`].
    pub service: String,
    /// A [`Way::key`].
    pub way: String,
    fields: BTreeMap<&'static str, String>,
    steps: BTreeMap<Step, Outcome>,
}

impl Test {
    /// Read a record; the error names the line that is wrong.
    pub fn parse(text: &str) -> Result<Self> {
        let mut t = Self {
            service: String::new(),
            way: String::new(),
            fields: BTreeMap::new(),
            steps: BTreeMap::new(),
        };
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = |why: &str| Error::msg(format!("line {}: {why}", n + 1));
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| bad("not a `key = value` line"))?;
            let (key, value) = (key.trim(), value.trim());
            if value.is_empty() {
                continue;
            }
            check_public(value).map_err(&bad)?;
            if key == "service" {
                t.service = value.into();
            } else if key == "way" {
                t.way = value.into();
            } else if let Some(field) = FIELDS.iter().find(|f| f.key == key) {
                if key == "date" && !is_date(value) {
                    return Err(bad("the date is written YYYY-MM-DD"));
                }
                t.fields.insert(field.key, value.into());
            } else if let Some(step) = Step::ALL.into_iter().find(|s| s.key() == key) {
                let outcome = Outcome::parse(value)
                    .ok_or_else(|| bad("a step is pass, fail or not offered"))?;
                if outcome == Outcome::NotOffered && !step.optional() {
                    return Err(bad("only subtitles can be missing from a service"));
                }
                t.steps.insert(step, outcome);
            } else {
                return Err(bad(&format!("unknown: {key}")));
            }
        }
        let known =
            super::by_id(&t.service).is_some_and(|p| p.routes.iter().any(|r| r.way.key() == t.way));
        if !known {
            return Err(Error::msg(format!(
                "no such service and way: {} {}",
                t.service, t.way
            )));
        }
        if t.field("date").is_empty() {
            return Err(Error::msg("the date is missing"));
        }
        Ok(t)
    }

    /// Empty when the record doesn't say.
    pub fn field(&self, key: &str) -> &str {
        self.fields.get(key).map_or("", String::as_str)
    }

    pub fn step(&self, step: Step) -> Option<Outcome> {
        self.steps.get(&step).copied()
    }

    /// What a verified way would still need: steps that weren't passed and
    /// facts that weren't written down.
    pub fn open(&self) -> Vec<&'static str> {
        let steps = Step::ALL
            .into_iter()
            .filter(|s| !matches!(self.step(*s), Some(Outcome::Pass | Outcome::NotOffered)))
            .map(Step::key);
        let fields = FIELDS
            .iter()
            .filter(|f| f.needed && self.field(f.key).is_empty())
            .map(|f| f.key);
        steps.chain(fields).collect()
    }

    /// What this one test shows. A site whose video doesn't play is no
    /// partial success.
    pub fn status(&self) -> Status {
        if self.step(Step::Plays) == Some(Outcome::Fail) {
            Status::Blocked
        } else if self.open().is_empty() {
            Status::Verified
        } else if self.steps.values().any(|o| *o == Outcome::Pass) {
            Status::Partly
        } else {
            Status::Untested
        }
    }

    /// "2027-01-03 · Firefox 162.0.2 · 1920x1080 · Intel N150"
    pub fn line(&self) -> String {
        ["date", "runtime", "resolution", "cpu"]
            .map(|k| self.field(k))
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// Records end up in public: no addresses, no links that carry a session.
fn check_public(value: &str) -> std::result::Result<(), &'static str> {
    let mut words = value.split([' ', ',', ';', '(', ')']);
    // "CPU @ 1.60GHz" and "3840x2160@60" are the harmless ones.
    if words.any(|w| w.contains('@') && w != "@" && !is_mode(w)) {
        return Err("looks like an e-mail address");
    }
    if value.contains("://") && value.contains(['?', '#']) {
        return Err("a link that may carry a session");
    }
    if value.len() > 300 || value.chars().any(char::is_control) {
        return Err("too long");
    }
    Ok(())
}

/// "3840x2160@60", "1920x1080@59.94Hz".
fn is_mode(word: &str) -> bool {
    let number = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.');
    word.split_once('@').is_some_and(|(size, rate)| {
        size.split_once('x')
            .is_some_and(|(w, h)| number(w) && number(h))
            && number(rate.trim_end_matches("Hz"))
    })
}

fn is_date(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
}

/// Every record on this TV, its own before the shipped ones, the newest
/// first, and what was wrong with the files that aren't records.
pub fn load(home: &Path) -> (Vec<Test>, Vec<String>) {
    load_from(&[home.join(OWN_DIR_REL), SHIPPED_DIR.into()])
}

pub(super) fn load_from(dirs: &[PathBuf]) -> (Vec<Test>, Vec<String>) {
    let (mut tests, mut problems) = (Vec::new(), Vec::new());
    for dir in dirs {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|d| d.filter_map(|e| Some(e.ok()?.path())).collect())
            .unwrap_or_default();
        files.retain(|p| p.extension().is_some_and(|e| e == "conf"));
        files.sort();
        let mut here = Vec::new();
        for file in files {
            match read(&file) {
                Ok(t) => here.push(t),
                Err(e) => problems.push(format!("{}: {e}", file.display())),
            }
        }
        here.sort_by(|a: &Test, b| b.field("date").cmp(a.field("date")));
        tests.extend(here);
    }
    (tests, problems)
}

fn read(file: &Path) -> Result<Test> {
    if std::fs::metadata(file)?.len() > MAX_BYTES {
        return Err(Error::msg("too long for a record"));
    }
    Test::parse(&std::fs::read_to_string(file)?)
}

/// The test that counts for one way to a service.
pub fn latest<'a>(tests: &'a [Test], service: &str, way: Way) -> Option<&'a Test> {
    tests
        .iter()
        .find(|t| t.service == service && t.way == way.key())
}

/// A record to fill in, with the `facts` this TV knows.
pub fn template(service: &str, way: Way, facts: &[(&str, String)]) -> String {
    let mut s = format!(
        "# A test of one streaming service on CatosTV, see docs/STREAMING-SERVICES.md.\n\
         # Public in the end: no names, addresses, passwords or links from your account.\n\
         service = {service}\nway = {}\n\n",
        way.key()
    );
    for f in FIELDS {
        let known = facts
            .iter()
            .find(|(k, _)| *k == f.key)
            .map_or("", |(_, v)| v);
        if !f.hint.is_empty() {
            s.push_str(&format!("# {}\n", f.hint));
        }
        s.push_str(&format!("{} = {known}\n", f.key));
    }
    s.push_str("\n# The nine steps: pass or fail; empty = not tried.\n");
    for step in Step::ALL {
        s.push_str(&format!(
            "# {}{}\n{} = \n",
            step.means(),
            if step.optional() {
                " (or: not offered)"
            } else {
                ""
            },
            step.key()
        ));
    }
    s
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::testutil::TempDir;

    const WEB: Way = Way::Website {
        url: "https://www.netflix.com/",
        widevine: true,
    };

    /// Everything passed and written down.
    pub fn complete() -> String {
        let mut s = String::from("service = netflix\nway = website\n");
        for f in FIELDS {
            let v = match f.key {
                "date" => "2027-01-03",
                "display" => "HDMI-A-1, 1920x1080@60",
                "error" => continue,
                _ => "something",
            };
            s.push_str(&format!("{} = {v}\n", f.key));
        }
        for step in Step::ALL {
            s.push_str(&format!("{} = pass\n", step.key()));
        }
        s
    }

    fn without(line: &str) -> String {
        complete()
            .lines()
            .filter(|l| !l.starts_with(&format!("{line} =")))
            .map(|l| format!("{l}\n"))
            .collect()
    }

    fn with(line: &str, value: &str) -> String {
        without(line) + &format!("{line} = {value}\n")
    }

    fn status(text: &str) -> Status {
        Test::parse(text).unwrap().status()
    }

    #[test]
    fn only_a_complete_record_verifies() {
        assert_eq!(status(&complete()), Status::Verified);
        for step in Step::ALL {
            // Any step left out or failed, and it isn't verified any more.
            assert_eq!(status(&without(step.key())), Status::Partly, "{step:?}");
            let failed = status(&with(step.key(), "fail"));
            if step == Step::Plays {
                assert_eq!(failed, Status::Blocked);
            } else {
                assert_eq!(failed, Status::Partly, "{step:?}");
            }
        }
        for f in FIELDS.iter().filter(|f| f.needed && f.key != "date") {
            let t = Test::parse(&without(f.key)).unwrap();
            assert_eq!(t.status(), Status::Partly, "{}", f.key);
            assert_eq!(t.open(), [f.key]);
        }
        for f in FIELDS.iter().filter(|f| !f.needed) {
            assert_eq!(status(&without(f.key)), Status::Verified, "{}", f.key);
        }
    }

    #[test]
    fn a_service_without_subtitles_can_be_verified() {
        assert_eq!(status(&with("subtitles", "not offered")), Status::Verified);
        for step in Step::ALL.into_iter().filter(|s| *s != Step::Subtitles) {
            let e = Test::parse(&with(step.key(), "not offered")).unwrap_err();
            assert!(e.to_string().contains("only subtitles"), "{e}");
        }
    }

    #[test]
    fn a_test_that_got_nowhere_proves_nothing() {
        let t = "service = netflix\nway = website\ndate = 2027-01-03\nopens = fail\n";
        assert_eq!(status(t), Status::Untested);
        assert_eq!(
            status(&t.replace("opens = fail", "opens = pass")),
            Status::Partly
        );
    }

    #[test]
    fn mistakes_are_named() {
        for (line, says) in [
            ("sing_in = pass", "unknown: sing_in"),
            ("opens = yes", "pass, fail or not offered"),
            ("just words", "key = value"),
            ("date = 3.1.2027", "YYYY-MM-DD"),
        ] {
            let e = Test::parse(&format!("{}{line}\n", complete())).unwrap_err();
            assert!(e.to_string().contains(says), "{line}: {e}");
        }
        assert!(Test::parse(&without("date")).is_err());
        for (service, way) in [("nettflix", "website"), ("netflix", "satellite"), ("", "")] {
            let t = format!("service = {service}\nway = {way}\ndate = 2027-01-03\n");
            assert!(Test::parse(&t).is_err(), "{service} {way}");
        }
    }

    #[test]
    fn nothing_personal_gets_in() {
        for (key, value) in [
            ("plan", "me@example.org"),
            ("plan", "standard, user1@host2"),
            ("plan", "standard, @somebody"),
            ("error", "https://www.netflix.com/watch/1?token=abc"),
            ("error", "https://example.org/#session"),
        ] {
            assert!(Test::parse(&with(key, value)).is_err(), "{value}");
        }
        assert!(Test::parse(&format!("{}password = hunter2\n", complete())).is_err());
        // A mode is no address.
        for mode in ["HDMI-A-1, 3840x2160@60", "1920x1080@59.94Hz (DP-1)"] {
            assert!(Test::parse(&with("display", mode)).is_ok(), "{mode}");
        }
        let cpu = "Intel(R) Core(TM) i5-8250U CPU @ 1.60GHz";
        assert!(Test::parse(&with("cpu", cpu)).is_ok());
        for f in FIELDS {
            assert!(
                !["password", "email", "account", "token", "cookie", "profile"].contains(&f.key)
            );
        }
    }

    #[test]
    fn this_tvs_own_tests_come_first_then_the_newest() {
        let t = TempDir::new("service-tests");
        let own = with("cpu", "own").replace("2027-01-03", "2027-01-01");
        t.write("own/a.conf", &own);
        // The names say nothing about the age.
        t.write(
            "shipped/a.conf",
            &with("cpu", "old").replace("2027", "2026"),
        );
        t.write("shipped/b.conf", &with("cpu", "new"));
        t.write("shipped/README.md", "not a record");
        t.write("shipped/wrong.conf", "what = ever\n");
        let dirs = [t.path().join("own"), t.path().join("shipped")];
        let (tests, problems) = load_from(&dirs);
        let cpus: Vec<_> = tests.iter().map(|t| t.field("cpu")).collect();
        assert_eq!(cpus, ["own", "new", "old"]);
        assert_eq!(latest(&tests, "netflix", WEB).unwrap().field("cpu"), "own");
        assert!(latest(&tests, "twitch", WEB).is_none());
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("wrong.conf") && problems[0].contains("unknown: what"));
        assert_eq!(load_from(&[t.path().join("nowhere")]), (vec![], vec![]));
    }

    #[test]
    fn the_template_is_a_record_to_fill_in() {
        let facts = [("date", "2027-01-03".into()), ("cpu", "Intel N150".into())];
        let text = template("netflix", WEB, &facts);
        let t = Test::parse(&text).unwrap();
        assert_eq!(
            (t.field("cpu"), t.status()),
            ("Intel N150", Status::Untested)
        );
        assert_eq!(t.line(), "2027-01-03 · Intel N150");
        // Every line a complete record needs is there to be filled in.
        for key in t.open() {
            assert!(text.contains(&format!("\n{key} = \n")), "{key}");
        }
        // Filling in the steps is what changes the status.
        let passed = text.replace(" = \n", " = pass\n");
        assert_eq!(Test::parse(&passed).unwrap().status(), Status::Verified);
    }
}
