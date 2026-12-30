//! What this TV has for the streaming services: the words behind
//! `catostv-diag providers`, and the facts a test record starts with.
//!
//! Made to be pasted into an issue, so nothing personal is read: of a
//! website's profile only which Widevine Firefox fetched into it, of Android
//! only which of the services' apps are there.

use super::record::{self, Test};
use super::website::{self, Added};
use super::{PROVIDERS, Provider, Route, Way};
use crate::apps::AppEntry;
use crate::process::{Cmd, Runner};
use crate::{android, debug, display, env};
use std::path::Path;
use std::time::Duration;

/// Where the facts come from.
pub struct Sources<'a> {
    /// `/`, or a folder standing in for it.
    pub root: &'a Path,
    pub home: &'a Path,
    /// The websites in `ui.conf`.
    pub added: &'a [Added],
    /// The apps that are installed.
    pub apps: &'a [AppEntry],
    /// The Android image the setup installed.
    pub image: Option<String>,
}

/// A website the user added.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Site {
    id: String,
    /// Protected video was allowed.
    allowed: bool,
    /// The version of Widevine Firefox has fetched for it.
    widevine: Option<String>,
}

#[derive(Debug, Default)]
pub struct Here {
    today: String,
    system: String,
    device: String,
    cpu: String,
    gpu: String,
    display: String,
    firefox: Option<String>,
    android: Option<String>,
    /// The service and way of every app that is there.
    apps: Vec<(&'static str, &'static str)>,
    sites: Vec<Site>,
    tests: Vec<Test>,
    problems: Vec<String>,
}

impl Here {
    pub fn read(r: &mut dyn Runner, from: &Sources) -> Self {
        let file = |rel: &str| {
            std::fs::read_to_string(from.root.join(rel))
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let mut first_line = |cmd: Cmd| -> Option<String> {
            let out = r.run_ok(&cmd.timeout(Duration::from_secs(5))).ok()?;
            let line = out.stdout.lines().next()?.trim().to_string();
            (!line.is_empty()).then_some(line)
        };
        let today = first_line(Cmd::new("date").arg("+%F")).unwrap_or_default();
        let firefox = first_line(Cmd::new(website::BROWSER).arg("--version"))
            .and_then(|l| Some(l.split_once("Firefox ")?.1.to_string()));
        // "mesa 1:26.1.2-1": the epoch and Arch's own number say nothing here.
        let mesa = first_line(Cmd::new("pacman").args(["-Q", "mesa"])).and_then(|l| {
            let version = l.split_once(' ')?.1;
            let version = version.split_once(':').map_or(version, |(_, v)| v);
            let version = version.rsplit_once('-').map_or(version, |(v, _)| v);
            Some(format!("Mesa {version}"))
        });
        let mut gpu = debug::gpus(&from.root.join("sys/class/drm"));
        gpu.extend(mesa);
        let nvidia = file("sys/module/nvidia/version");
        if !nvidia.is_empty() {
            gpu.push(format!("NVIDIA {nvidia}"));
        }
        let screens = display::outputs(r).unwrap_or_default();
        let screens = screens.iter().filter_map(|o| {
            let mode = o.current_mode()?;
            Some(format!("{}, {}", o.name, mode.wlr_arg()))
        });
        let kernel = file("proc/sys/kernel/osrelease");
        let commit = env::commit().map_or(String::new(), |c| format!(" ({c})"));
        let linux = if kernel.is_empty() {
            String::new()
        } else {
            format!(", Linux {kernel}")
        };
        let apps = PROVIDERS
            .iter()
            .flat_map(|p| p.routes.iter().map(move |route| (p, route.way)))
            .filter(|(p, way)| from.apps.iter().any(|a| p.is_app(*way, a)))
            .map(|(p, way)| (p.id, way.key()))
            .collect();
        let sites = from.added.iter().map(|a| Site {
            id: a.id.clone(),
            allowed: a.widevine,
            widevine: widevine(&website::profile_dir(from.home, &a.id)),
        });
        let (tests, problems) = record::load(from.home);
        let home = from.home.to_string_lossy().into_owned();
        Self {
            today,
            system: format!("CatosTV {}{commit}{linux}", env::version()),
            device: device(&file),
            cpu: file("proc/cpuinfo")
                .lines()
                .find_map(|l| Some(l.strip_prefix("model name")?.split_once(':')?.1.trim()))
                .unwrap_or_default()
                .to_string(),
            gpu: gpu.join(", "),
            display: screens.collect::<Vec<_>>().join("; "),
            firefox,
            android: from.image.as_deref().map(android::image_label),
            apps,
            sites: sites.collect(),
            tests,
            problems: problems.iter().map(|p| p.replace(&home, "~")).collect(),
        }
    }

    /// What a record of a test of `way` can start with.
    pub fn facts(&self, service: &str, way: Way) -> Vec<(&'static str, String)> {
        let (runtime, app, source) = match way {
            Way::Website { url, .. } => {
                let firefox = self.firefox.iter().map(|v| format!("Firefox {v}"));
                let widevine = self.site(service).and_then(|s| s.widevine.as_ref());
                let widevine = widevine.map(|v| format!("Widevine {v}"));
                let runtime: Vec<_> = firefox.chain(widevine).collect();
                (runtime.join(", "), "website", url)
            }
            Way::AndroidTv { .. } => (self.android.clone().unwrap_or_default(), "", ""),
            Way::Catos(_) => (format!("CatosTV {}", env::version()), "", ""),
        };
        vec![
            ("date", self.today.clone()),
            ("device", self.device.clone()),
            ("cpu", self.cpu.clone()),
            ("gpu", self.gpu.clone()),
            ("display", self.display.clone()),
            ("os", self.system.clone()),
            ("runtime", runtime),
            ("app", app.into()),
            ("source", source.into()),
        ]
    }

    /// Every service in short, or everything about one of them.
    pub fn report(&self, only: Option<&'static Provider>) -> String {
        let mut s = String::new();
        let mut line = |l: &str| {
            s.push_str(l.trim_end());
            s.push('\n');
        };
        line(&format!("{}, {}", self.system, self.today));
        line(&match &self.firefox {
            Some(v) => format!("Firefox {v}"),
            None => "Firefox is not installed".into(),
        });
        line(match &self.android {
            Some(image) => image,
            None => "Android is not set up",
        });
        line(&format!("Records of tests: {}", self.tests.len()));
        for p in &self.problems {
            line(&format!("  not a record: {p}"));
        }
        for p in PROVIDERS {
            if only.is_some_and(|o| o.id != p.id) {
                continue;
            }
            let status = p.status(&self.tests).label();
            line("");
            line(&format!("{} ({}): {status}", p.name, p.id));
            if only.is_some() {
                line(&format!("  account   {}", p.account));
                if !p.region.is_empty() {
                    line(&format!("  region    {}", p.region));
                }
                line(&format!("  read on   {}", p.checked));
            }
            for route in p.routes {
                let test = record::latest(&self.tests, p.id, route.way);
                let status = route.status(test).label();
                let here = self.on_this_tv(p, route);
                line(&format!("  {:<9} {status} · {here}", route.way.key()));
                if only.is_some() {
                    for l in about(route, test) {
                        line(&format!("            {l}"));
                    }
                }
            }
        }
        s
    }

    fn site(&self, service: &str) -> Option<&Site> {
        self.sites.iter().find(|s| s.id == service)
    }

    fn on_this_tv(&self, p: &Provider, route: &Route) -> String {
        let there = self.apps.contains(&(p.id, route.way.key()));
        match (route.way, self.site(p.id)) {
            (Way::Website { widevine, .. }, Some(site)) => {
                let mut s = String::from("added");
                if widevine {
                    s += match (site.allowed, &site.widevine) {
                        (true, Some(_)) => ", protected video allowed",
                        (true, None) => ", protected video allowed, no Widevine yet",
                        (false, _) => ", protected video not allowed",
                    };
                }
                if let Some(v) = &site.widevine {
                    s += &format!(", Widevine {v}");
                }
                s
            }
            (Way::Website { .. }, None) => "not added".into(),
            _ if there => "installed".into(),
            _ => "not installed".into(),
        }
    }
}

/// What is known about one way, a line each.
fn about(route: &Route, test: Option<&Test>) -> Vec<String> {
    let mut lines = vec![
        route.explanation(test).to_string(),
        format!("Starts: {}", route.way.target()),
    ];
    if !route.device.is_empty() {
        lines.push(format!("Needs: {}", route.device));
    }
    lines.push(format!("Copy protection: {}", route.protection));
    if let Some(t) = test {
        lines.push(format!("Tested: {}", t.line()));
        let open = t.open();
        if !open.is_empty() {
            lines.push(format!("Still open: {}", open.join(", ")));
        }
        if !t.field("error").is_empty() {
            lines.push(format!("Error: {}", t.field("error")));
        }
    }
    let sources = route.sources.iter().map(|s| format!("Source: {}", s.url));
    lines.extend(sources);
    lines.retain(|l| !l.is_empty());
    lines
}

/// "Beelink EQ14": what the maker wrote into the firmware, or into the main
/// board of a computer somebody built. Serial numbers are other files.
fn device(file: &dyn Fn(&str) -> String) -> String {
    const EMPTY: [&str; 6] = [
        "to be filled by o.e.m.",
        "system manufacturer",
        "system product name",
        "default string",
        "not specified",
        "o.e.m.",
    ];
    let pair = |maker: &str, name: &str| {
        let words = [maker, name].map(|f| file(&format!("sys/class/dmi/id/{f}")));
        let known = |w: &String| !w.is_empty() && !EMPTY.contains(&w.to_lowercase().as_str());
        words.iter().all(known).then(|| words.join(" "))
    };
    pair("sys_vendor", "product_name")
        .or_else(|| pair("board_vendor", "board_name"))
        .unwrap_or_default()
}

/// Firefox keeps the module below its version: `gmp-widevinecdm/4.10.3112.0`.
fn widevine(profile: &Path) -> Option<String> {
    let versions = std::fs::read_dir(profile.join("gmp-widevinecdm")).ok()?;
    let number = |v: &String| v.chars().all(|c| c.is_ascii_digit() || c == '.');
    versions
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(number)
        .max_by_key(|v| {
            v.split('.')
                .map(|n| n.parse().unwrap_or(0))
                .collect::<Vec<u32>>()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Result;
    use crate::process::Output;
    use crate::providers::by_id;
    use crate::providers::record::OWN_DIR_REL;
    use crate::testutil::TempDir;

    /// A TV that answers like a real one.
    struct Tv {
        firefox: bool,
    }

    impl Runner for Tv {
        fn run(&mut self, cmd: &Cmd) -> Result<Output> {
            let line = format!("{} {}", cmd.program, cmd.args.join(" "));
            Ok(match line.trim() {
                "date +%F" => Output::ok("2027-01-03\n"),
                "firefox --version" if self.firefox => Output::ok("Mozilla Firefox 162.0.2\n"),
                "pacman -Q mesa" if self.firefox => Output::ok("mesa 1:26.1.2-3\n"),
                "wlr-randr" if self.firefox => Output::ok(
                    "HDMI-A-1 \"Sony SONY TV 0x01010101\"\n  Make: Sony\n  Serial: 0x01010101\n\
                     \u{20} Enabled: yes\n  Modes:\n\
                     \u{20}   3840x2160 px, 59.940000 Hz (preferred, current)\n\
                     \u{20}   1920x1080 px, 60.000000 Hz\n\
                     DP-1 \"Off\"\n  Enabled: no\n",
                ),
                other => Output::failed(1, format!("unexpected: {other}")),
            })
        }
    }

    fn added(id: &str, widevine: bool) -> Added {
        Added {
            id: id.into(),
            widevine,
        }
    }

    /// Netflix and Twitch were added, YouTube is there twice, and there is
    /// plenty that is nobody's business.
    fn a_tv(dir: &TempDir) -> Here {
        for (file, text) in [
            ("sys/class/dmi/id/sys_vendor", "Beelink\n"),
            ("sys/class/dmi/id/product_name", "EQ14\n"),
            ("sys/class/dmi/id/product_serial", "SECRET-SERIAL\n"),
            (
                "proc/cpuinfo",
                "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i5-8250U CPU @ 1.60GHz\n",
            ),
            ("proc/sys/kernel/osrelease", "7.0.1-arch1-1\n"),
            ("sys/class/drm/card1/device/vendor", "0x8086\n"),
        ] {
            dir.write(file, text);
        }
        let profile = "home/.local/share/catostv/firefox/netflix";
        for file in [
            "gmp-widevinecdm/4.10.3112.0/manifest.json",
            "gmp-widevinecdm/4.9.3200.1/manifest.json",
            "gmp-widevinecdm/tmp/x",
            "cookies.sqlite",
            "logins-SECRET.json",
        ] {
            dir.write(&format!("{profile}/{file}"), "SECRET");
        }
        let home = dir.path().join("home");
        let mut youtube = website::entry(by_id("twitch").unwrap(), &home).unwrap();
        youtube.source = crate::apps::AppSource::Android {
            package: "com.google.android.youtube.tv".into(),
        };
        let cattube = crate::catos_apps::App::CatTube.local_entry("/usr/bin/cattube".into());
        Here::read(
            &mut Tv { firefox: true },
            &Sources {
                root: dir.path(),
                home: &home,
                added: &[added("netflix", true), added("twitch", false)],
                apps: &[youtube, cattube],
                image: Some("atv16-gapps".into()),
            },
        )
    }

    #[test]
    fn the_report_says_what_this_tv_has() {
        let dir = TempDir::new("here");
        let text = a_tv(&dir).report(None);
        let expect = [
            ", Linux 7.0.1-arch1-1, 2027-01-03\nFirefox 162.0.2\nAndroid TV 16 · Google Play\n\
             Records of tests: 0\n",
            "\nYouTube (youtube): Untested\n  catostv   Untested · installed\n  \
             android   Untested · installed\n",
            "\nNetflix (netflix): Untested\n  \
             android   Blocked by provider/device requirements · not installed\n  \
             website   Untested · added, protected video allowed, Widevine 4.10.3112.0\n",
            "website   Untested · added\n",
            "\nDisney+ (disney-plus): Blocked by provider/device requirements\n",
            "website   Untested · not added\n",
        ];
        for part in expect {
            assert!(text.contains(part), "missing: {part}\nin: {text}");
        }
        // In short: the reasons are a question about one service.
        assert!(!text.contains("Source: ") && !text.contains("https://"));
        for p in PROVIDERS {
            assert!(text.contains(p.id), "{}", p.id);
        }
    }

    #[test]
    fn one_service_with_everything_that_is_known() {
        let dir = TempDir::new("here-one");
        dir.write(
            &format!("home/{OWN_DIR_REL}/netflix.conf"),
            "service = netflix\nway = website\ndate = 2027-01-02\nruntime = Firefox 162.0.1\n\
             opens = pass\nsign_in = pass\nerror = F7355-1204\n",
        );
        dir.write(&format!("home/{OWN_DIR_REL}/broken.conf"), "hello\n");
        let text = a_tv(&dir).report(by_id("netflix"));
        let expect = [
            "Records of tests: 1\n  not a record: ~/.config/catostv/service-tests/broken.conf: line 1",
            "\nNetflix (netflix): Partially verified\n  account   Netflix membership\n  \
             read on   2026-12-29\n",
            "Netflix only runs on Android devices certified by Google.",
            "Starts: com.netflix.ninja\n            Needs: A Play Protect certified device\n",
            "Copy protection: HD needs Widevine L1",
            "Source: https://help.netflix.com/en/node/57688\n",
            "  website   Partially verified · added",
            "Starts: https://www.netflix.com/\n",
            "Tested: 2027-01-02 · Firefox 162.0.1\n",
            "Still open: official, plays, controls, subtitles, remote, quality, repeat, region",
            "Error: F7355-1204\n",
        ];
        for part in expect {
            assert!(text.contains(part), "missing: {part}\nin: {text}");
        }
        assert!(!text.contains("Twitch"));
    }

    #[test]
    fn a_record_starts_with_what_this_tv_knows() {
        let dir = TempDir::new("here-facts");
        let here = a_tv(&dir);
        let service = by_id("netflix").unwrap();
        let web = service.website().unwrap().way;
        let text = record::template("netflix", web, &here.facts("netflix", web));
        for line in [
            "date = 2027-01-03",
            "device = Beelink EQ14",
            "cpu = Intel(R) Core(TM) i5-8250U CPU @ 1.60GHz",
            "gpu = Intel (no driver), Mesa 26.1.2",
            "display = HDMI-A-1, 3840x2160@59.940Hz",
            "runtime = Firefox 162.0.2, Widevine 4.10.3112.0",
            "app = website",
            "source = https://www.netflix.com/",
        ] {
            assert!(text.contains(&format!("\n{line}\n")), "{line}\n{text}");
        }
        assert!(text.contains("\nos = CatosTV ") && text.contains(", Linux 7.0.1-arch1-1\n"));
        // It is a record, and one that claims nothing yet.
        let test = Test::parse(&text).unwrap();
        assert_eq!(test.status(), super::super::Status::Untested);

        let youtube = by_id("youtube").unwrap();
        for route in youtube.routes {
            let facts = here.facts("youtube", route.way);
            let text = record::template("youtube", route.way, &facts);
            Test::parse(&text).unwrap();
            let runtime = match route.way {
                Way::Catos(_) => "\nruntime = CatosTV ",
                _ => "\nruntime = Android TV 16 · Google Play\n",
            };
            assert!(text.contains(runtime), "{text}");
        }
    }

    #[test]
    fn a_site_that_was_never_opened_has_no_widevine_yet() {
        let dir = TempDir::new("here-new-site");
        dir.write(
            ".local/share/catostv/firefox/crunchyroll/gmp-widevinecdm/tmp/x",
            "",
        );
        let of = |allowed| {
            let here = Here::read(
                &mut Tv { firefox: true },
                &Sources {
                    root: dir.path(),
                    home: dir.path(),
                    added: &[added("crunchyroll", allowed)],
                    apps: &[],
                    image: None,
                },
            );
            here.report(by_id("crunchyroll"))
        };
        let line = "  website   Untested · added, protected video";
        assert!(of(true).contains(&format!("{line} allowed, no Widevine yet\n")));
        assert!(of(false).contains(&format!("{line} not allowed\n")));
    }

    #[test]
    fn nothing_personal_is_in_it() {
        let dir = TempDir::new("here-private");
        let here = a_tv(&dir);
        let web = by_id("netflix").unwrap().website().unwrap().way;
        let facts = here.facts("netflix", web);
        let all = format!(
            "{}{}{}{facts:?}",
            here.report(None),
            here.report(by_id("netflix")),
            here.report(by_id("twitch"))
        );
        for secret in [
            "SECRET",
            "0x01010101",
            "Sony",
            &*dir.path().to_string_lossy(),
        ] {
            assert!(!all.contains(secret), "{secret} in {all}");
        }
    }

    #[test]
    fn a_tv_that_has_nothing_says_so() {
        let dir = TempDir::new("here-empty");
        let mut tv = Tv { firefox: false };
        let from = Sources {
            root: dir.path(),
            home: dir.path(),
            added: &[],
            apps: &[],
            image: None,
        };
        let here = Here::read(&mut tv, &from);
        let text = here.report(None);
        assert!(text.contains("\nFirefox is not installed\nAndroid is not set up\n"));
        assert!(!text.contains("· installed") && !text.contains("· added"));
        let web = by_id("twitch").unwrap().website().unwrap().way;
        let facts = here.facts("twitch", web);
        let of = |key| facts.iter().find(|(k, _)| *k == key).unwrap().1.clone();
        assert_eq!((of("runtime"), of("device"), of("gpu")), Default::default());
    }

    #[test]
    fn a_computer_somebody_built_is_known_by_its_board() {
        let of = |files: &[(&str, &str)]| {
            let file = |f: &str| {
                let name = f.rsplit('/').next().unwrap();
                let hit = files.iter().find(|(k, _)| *k == name);
                hit.map_or(String::new(), |(_, v)| v.to_string())
            };
            device(&file)
        };
        let board = [
            ("sys_vendor", "To Be Filled By O.E.M."),
            ("product_name", "To Be Filled By O.E.M."),
            ("board_vendor", "ASRock"),
            ("board_name", "N100DC-ITX"),
        ];
        assert_eq!(of(&board), "ASRock N100DC-ITX");
        assert_eq!(of(&board[..2]), "");
        assert_eq!(of(&[("sys_vendor", "Dell Inc.")]), "");
    }
}
