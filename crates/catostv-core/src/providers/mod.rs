//! Streaming services: the official ways to watch each one on CatosTV, what
//! the service itself says about them, and what has been tried.
//!
//! Everything about a service is data in [`PROVIDERS`]. The Store's section,
//! the launch code, `catostv-diag providers` and `docs/STREAMING-SERVICES.md`
//! all read it from there, so another service is another entry and nothing
//! else.
//!
//! How well a way works is **never written down here**. [`Route::status`]
//! works it out: blocked where the service rules out what CatosTV is,
//! otherwise whatever the records of real tests show ([`record`]). Without a
//! record there is no claim.
//!
//! What CatosTV does not do, on purpose: pass itself off as a certified
//! device or another browser, ship or change a DRM module, or fetch a
//! service's app from anywhere but its official shop. A service that rules
//! CatosTV out is shown with that reason.

pub mod here;
pub mod record;
pub mod website;

use crate::apps::{AppEntry, AppSource};
use crate::catos_apps::App as CatosApp;
use record::Test;

/// How well a service, or one way to watch it, works on CatosTV.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Blocked,
    Untested,
    Partly,
    Verified,
}

impl Status {
    pub const ALL: [Self; 4] = [Self::Verified, Self::Partly, Self::Blocked, Self::Untested];

    pub fn label(self) -> &'static str {
        match self {
            Self::Verified => "Verified",
            Self::Partly => "Partially verified",
            Self::Blocked => "Blocked by provider/device requirements",
            Self::Untested => "Untested",
        }
    }
}

/// How an app or page can be operated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// Arrows move from item to item.
    Focus,
    /// OK, Back and Menu do what they say.
    Buttons,
    /// A mouse, or a remote used as one.
    Pointer,
    Keyboard,
    /// Play, pause, forward, rewind.
    MediaKeys,
}

impl Input {
    pub fn label(self) -> &'static str {
        match self {
            Self::Focus => "Focus navigation",
            Self::Buttons => "Buttons",
            Self::Pointer => "Pointer",
            Self::Keyboard => "Keyboard",
            Self::MediaKeys => "Media keys",
        }
    }
}

/// One official way to a service, and with it how it is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// CatosTV's own app for it.
    Catos(CatosApp),
    /// The service's app for Android TV, from Google Play.
    AndroidTv { package: &'static str },
    /// The service's website, full screen in Firefox. `widevine`: its films
    /// need Google's Widevine, which Firefox fetches when the user agreed.
    Website { url: &'static str, widevine: bool },
}

impl Way {
    /// The word used in records and on the command line.
    pub fn key(self) -> &'static str {
        match self {
            Self::Catos(_) => "catostv",
            Self::AndroidTv { .. } => "android",
            Self::Website { .. } => "website",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Catos(_) => "CatosTV app",
            Self::AndroidTv { .. } => "Android TV app",
            Self::Website { .. } => "Website",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Catos(app) => app.icon(),
            Self::AndroidTv { .. } => "android",
            Self::Website { .. } => "globe",
        }
    }

    /// What it runs in.
    pub fn runtime(self) -> &'static str {
        match self {
            Self::Catos(_) => "CatosTV",
            Self::AndroidTv { .. } => "Android with Google Play",
            Self::Website { .. } => "Firefox",
        }
    }

    /// The package, address or app it stands for.
    pub fn target(self) -> &'static str {
        match self {
            Self::Catos(app) => app.id(),
            Self::AndroidTv { package } => package,
            Self::Website { url, .. } => url,
        }
    }

    /// What this kind of app takes. Whether a certain service reacts to all
    /// of it is for its test record to say.
    pub fn inputs(self) -> &'static [Input] {
        match self {
            Self::Catos(_) => &[
                Input::Focus,
                Input::Buttons,
                Input::Keyboard,
                Input::MediaKeys,
            ],
            Self::AndroidTv { .. } => &[Input::Focus, Input::Buttons, Input::MediaKeys],
            Self::Website { .. } => &[Input::Pointer, Input::Keyboard, Input::MediaKeys],
        }
    }
}

/// Where a statement comes from, and what it says there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    pub url: &'static str,
    /// In quotes: their words. Otherwise: ours, for a table or list.
    pub says: &'static str,
}

impl Source {
    /// "help.netflix.com"; a file of this repository by its name.
    pub fn place(&self) -> &'static str {
        let rest = self.url.split_once("://").map_or(self.url, |(_, r)| r);
        rest.split('/').next().unwrap_or(rest)
    }
}

/// One way to a service, with everything that is known beforehand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub way: Way,
    /// Why this can't work on CatosTV as it is: the service or the runtime
    /// rules it out. `None`: nothing published speaks against it.
    pub blocked: Option<&'static str>,
    /// One line worth knowing before: a limit, or how signing in works.
    pub note: &'static str,
    /// The device or version the service asks for.
    pub device: &'static str,
    /// What the service publishes about copy protection and quality.
    pub protection: &'static str,
    pub sources: &'static [Source],
}

impl Route {
    /// How well it works, from what stands in the way and from `test`.
    /// Somebody getting a film to play doesn't turn a way the service rules
    /// out into a supported one.
    pub fn status(&self, test: Option<&Test>) -> Status {
        match (self.blocked, test) {
            (Some(_), _) => Status::Blocked,
            (None, Some(t)) => t.status(),
            (None, None) => Status::Untested,
        }
    }

    /// The line under its name: why it is blocked, else the note.
    pub fn explanation(&self, test: Option<&Test>) -> &'static str {
        match self.blocked {
            Some(why) => why,
            None if self.status(test) == Status::Blocked => DIDNT_PLAY,
            None => self.note,
        }
    }
}

/// A streaming service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub blurb: &'static str,
    /// The account and plan it needs.
    pub account: &'static str,
    /// Where it can be used; empty when no limit was found.
    pub region: &'static str,
    /// The day its sources were read, YYYY-MM-DD.
    pub checked: &'static str,
    /// In the order CatosTV recommends them.
    pub routes: &'static [Route],
}

/// Nothing the service publishes speaks against it, but a test does.
pub const DIDNT_PLAY: &str = "Videos didn't play in the last test.";

const ITEM: &str = "catostv:service:";

impl Provider {
    /// Its id among the Store's items.
    pub fn item_id(&self) -> String {
        format!("{ITEM}{}", self.id)
    }

    /// The best any of its ways does.
    pub fn status(&self, tests: &[Test]) -> Status {
        self.routes
            .iter()
            .map(|r| r.status(record::latest(tests, self.id, r.way)))
            .max()
            .unwrap_or(Status::Untested)
    }

    pub fn website(&self) -> Option<&'static Route> {
        self.routes
            .iter()
            .find(|r| matches!(r.way, Way::Website { .. }))
    }

    /// Is `app` this service, by this way?
    pub fn is_app(&self, way: Way, app: &AppEntry) -> bool {
        match (way, &app.source) {
            (Way::Catos(own), _) => own.matches_entry(app),
            (Way::AndroidTv { package }, AppSource::Android { package: p }) => p == package,
            (Way::Website { .. }, AppSource::Website { service }) => service == self.id,
            _ => false,
        }
    }
}

pub fn by_id(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

pub fn by_item_id(id: &str) -> Option<&'static Provider> {
    by_id(id.strip_prefix(ITEM)?)
}

/// CatosTV's Android has software copy protection only: the project's own
/// guide says what that means for these services.
const L3: Source = Source {
    url: "ANDROID.md",
    says: "“Apps that insist on hardware protection, such as Netflix, Prime Video and Disney+, refuse to play, keep loading or drop to low quality.”",
};

const PLAY: Source = Source {
    url: "https://support.google.com/googleplay/answer/7165974",
    says: "“Only Play Protect certified devices are eligible to include Google apps, like the Google Play Store app.”",
};

const NOTHING_FOUND: &str = "Nothing published was found.";

/// The services, in the order they are shown.
pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "youtube",
        name: "YouTube",
        blurb: "Videos, music and live streams",
        account: "Free",
        region: "",
        checked: "2026-12-29",
        routes: &[
            Route {
                way: Way::Catos(CatosApp::CatTube),
                blocked: None,
                note: "CatosTV's own YouTube app",
                device: "",
                protection: NOTHING_FOUND,
                sources: &[Source {
                    url: "https://github.com/coderastic/CatTube",
                    says: "CatosTV's YouTube client; not made by YouTube.",
                }],
            },
            Route {
                way: Way::AndroidTv {
                    package: "com.google.android.youtube.tv",
                },
                blocked: None,
                note: "Plays once this TV is registered with Google",
                device: "Google Play, so a device registered with Google",
                protection: NOTHING_FOUND,
                sources: &[
                    Source {
                        url: "https://play.google.com/store/apps/details?id=com.google.android.youtube.tv",
                        says: "YouTube for Android TV, by Google LLC.",
                    },
                    Source {
                        url: "ANDROID.md",
                        says: "“YouTube for Android TV plays once the TV is registered.”",
                    },
                    PLAY,
                ],
            },
        ],
    },
    Provider {
        id: "netflix",
        name: "Netflix",
        blurb: "Films and series",
        account: "Netflix membership",
        region: "",
        checked: "2026-12-29",
        routes: &[
            Route {
                way: Way::AndroidTv {
                    package: "com.netflix.ninja",
                },
                blocked: Some(
                    "Netflix only runs on Android devices certified by Google. CatosTV's Android isn't one.",
                ),
                note: "",
                device: "A Play Protect certified device",
                protection: "HD needs Widevine L1 (said of phones and tablets), Ultra HD needs HDCP 2.2.",
                sources: &[
                    Source {
                        url: "https://help.netflix.com/en/node/57688",
                        says: "“If your device isn't certified, you'll need to use a supported device to watch Netflix.”",
                    },
                    Source {
                        url: "https://help.netflix.com/en/node/23939",
                        says: "HD needs Widevine L1. “If your device is rooted or uses a modified OS version, you might not be able to download the Netflix app.”",
                    },
                    Source {
                        url: "https://help.netflix.com/en/node/23924",
                        says: "Ultra HD needs HDCP 2.2.",
                    },
                    L3,
                ],
            },
            Route {
                way: Way::Website {
                    url: "https://www.netflix.com/",
                    widevine: true,
                },
                blocked: None,
                note: "Up to 1080p. Netflix gives no guarantee and no support on Linux.",
                device: "Firefox 129 or later",
                protection: "Up to Full HD (1080p) in Firefox on Linux.",
                sources: &[Source {
                    url: "https://help.netflix.com/en/node/30081",
                    says: "“You can watch Netflix on some computers with GNU/Linux operating systems (OS).” “Due to the many configurations of Linux, we can't guarantee Netflix will work on devices with a Linux OS and may have issues.”",
                }],
            },
        ],
    },
    Provider {
        id: "crunchyroll",
        name: "Crunchyroll",
        blurb: "Anime",
        account: "Crunchyroll account",
        region: "",
        checked: "2026-12-29",
        routes: &[
            Route {
                way: Way::AndroidTv {
                    package: "com.crunchyroll.crunchyroid",
                },
                blocked: None,
                note: "Sign in with a code at crunchyroll.com/activate",
                device: "",
                protection: NOTHING_FOUND,
                sources: &[
                    Source {
                        url: "https://play.google.com/store/apps/details?id=com.crunchyroll.crunchyroid",
                        says: "Crunchyroll, by Crunchyroll, LLC, listed for TVs too.",
                    },
                    Source {
                        url: "https://www.crunchyroll.com/activate",
                        says: "Codes for Android TV and Google TV.",
                    },
                ],
            },
            Route {
                way: Way::Website {
                    url: "https://www.crunchyroll.com/",
                    widevine: true,
                },
                blocked: None,
                note: "Crunchyroll supports Firefox but says nothing about Linux.",
                device: "Firefox 117 or later",
                protection: NOTHING_FOUND,
                sources: &[Source {
                    url: "https://help.crunchyroll.com/hc/en-us/articles/204537599-Basic-Video-Help-Browser-Streaming",
                    says: "Chrome 117, Firefox 117, Edge 117 or later and Safari 16.1 or later; nothing about Linux.",
                }],
            },
        ],
    },
    Provider {
        id: "hulu",
        name: "Hulu",
        blurb: "Films, series and live TV",
        account: "Hulu subscription",
        region: "United States only",
        checked: "2026-12-29",
        routes: &[
            Route {
                way: Way::AndroidTv {
                    package: "com.hulu.livingroomplus",
                },
                blocked: None,
                note: "Hulu supports some Android TV models, not all.",
                device: "Some Android TV models with Android 6 or later",
                protection: NOTHING_FOUND,
                sources: &[
                    Source {
                        url: "https://help.hulu.com/article/hulu-supported-android-tv",
                        says: "“Hulu is supported on a variety of Android TV models with Android OS 6.0 or later”; “not all devices using an Android TV operating system will be supported.”",
                    },
                    Source {
                        url: "https://www.hulu.com/terms",
                        says: "“The ESPN and Hulu Services are only available in the United States and certain of its territories.”",
                    },
                ],
            },
            Route {
                way: Way::Website {
                    url: "https://www.hulu.com/",
                    widevine: true,
                },
                blocked: Some(
                    "Hulu's website supports Windows, macOS and ChromeOS. Linux isn't on its list.",
                ),
                note: "",
                device: "Windows 10, macOS 10.13 or ChromeOS",
                protection: "720p needs a browser that can check HDCP; Firefox stops at 480p.",
                sources: &[Source {
                    url: "https://help.hulu.com/article/hulu-supported-computers",
                    says: "“Mac OS X 10.13 or above, Microsoft Windows 10 or above, and the latest version of Chrome OS.”",
                }],
            },
        ],
    },
    Provider {
        id: "disney-plus",
        name: "Disney+",
        blurb: "Films and series",
        account: "Disney+ subscription",
        region: "Where Disney+ is offered",
        checked: "2026-12-29",
        routes: &[
            Route {
                way: Way::AndroidTv {
                    package: "com.disney.disneyplus",
                },
                blocked: Some(
                    "CatosTV's Android has software copy protection only (Widevine L3). Disney+ refuses to play, keeps loading or drops to low quality.",
                ),
                note: "",
                device: "One of the Android TV models Disney+ lists, with Android 6 or later",
                protection: NOTHING_FOUND,
                sources: &[
                    Source {
                        url: "https://help.disneyplus.com/en-GB/article/disneyplus-en-ee-android-tv",
                        says: "“Disney+ supports a range of Android TV models and set-top boxes with Android OS 6.0 or later, including:” a list of models.",
                    },
                    L3,
                ],
            },
            Route {
                way: Way::Website {
                    url: "https://www.disneyplus.com/",
                    widevine: true,
                },
                blocked: Some(
                    "Disney+'s website supports Windows, macOS and ChromeOS. Linux isn't on its list.",
                ),
                note: "",
                device: "Windows 10, macOS 11 or ChromeOS",
                protection: NOTHING_FOUND,
                sources: &[Source {
                    url: "https://help.disneyplus.com/article/disneyplus-computer-browser-requirements",
                    says: "Windows 10, macOS 11 or later and ChromeOS; Linux isn't mentioned.",
                }],
            },
        ],
    },
    Provider {
        id: "prime-video",
        name: "Prime Video",
        blurb: "Films and series",
        account: "Amazon Prime or Prime Video membership",
        region: "",
        checked: "2026-12-29",
        routes: &[
            Route {
                way: Way::AndroidTv {
                    package: "com.amazon.amazonvideo.livingroom",
                },
                blocked: Some(
                    "CatosTV's Android has software copy protection only (Widevine L3). Prime Video refuses to play, keeps loading or drops to low quality.",
                ),
                note: "",
                device: "Google TV; Android TV isn't named",
                protection: "Up to Ultra HD on Google TV.",
                sources: &[
                    Source {
                        url: "https://www.primevideo.com/help?nodeId=GTAQMQBSRQKKE9FJ",
                        says: "Lists “Google TV/TV Streamer”, up to Ultra HD.",
                    },
                    L3,
                ],
            },
            Route {
                way: Way::Website {
                    url: "https://www.primevideo.com/",
                    widevine: true,
                },
                blocked: None,
                note: "Standard definition only: Prime Video limits the quality on Linux.",
                device: "The latest Firefox",
                protection: "Standard definition on everything but Windows and macOS.",
                sources: &[Source {
                    url: "https://www.primevideo.com/help?nodeId=GUX9FYHU5D8LC9EJ",
                    says: "“Prime Video is available via a web browser on a computer running Windows, macOS, Chrome OS, or Linux.” “If you're running an operating system other than Windows or macOS, playback is restricted to standard definition.”",
                }],
            },
        ],
    },
    Provider {
        id: "twitch",
        name: "Twitch",
        blurb: "Live streams",
        account: "Free",
        region: "",
        checked: "2026-12-29",
        routes: &[
            Route {
                way: Way::AndroidTv {
                    package: "tv.twitch.android.app",
                },
                blocked: None,
                note: "Chat is read-only. Finish signing in on a phone or computer.",
                device: "Android TV or Google TV with Google Play",
                protection: NOTHING_FOUND,
                sources: &[
                    Source {
                        url: "https://help.twitch.tv/s/article/twitch-on-tv?language=en_US",
                        says: "Android TV, Google TV and NVIDIA Shield through Google Play; chat is view-only.",
                    },
                    Source {
                        url: "ANDROID.md",
                        says: "Twitch plays normally.",
                    },
                ],
            },
            Route {
                way: Way::Website {
                    url: "https://www.twitch.tv/",
                    widevine: false,
                },
                blocked: None,
                note: "Twitch supports Firefox but says nothing about Linux.",
                device: "One of the two latest versions of Firefox",
                protection: NOTHING_FOUND,
                sources: &[Source {
                    url: "https://help.twitch.tv/s/article/supported-browsers?language=en_US",
                    says: "The two latest versions of Chrome and Firefox; nothing about Linux.",
                }],
            },
        ],
    },
];

/// The part of `docs/STREAMING-SERVICES.md` that is made from this catalog and
/// the shipped records: every way with its status, then the facts and where
/// they are from.
pub fn markdown(tests: &[Test]) -> String {
    let mut s = match tests.len() {
        0 => "Nobody has recorded a test on CatosTV yet, so nothing here is verified.\n\n".into(),
        n => format!("Tests on record: {n}.\n\n"),
    };
    s += "| Service | Way | Status | What to know |\n| --- | --- | --- | --- |\n";
    for p in PROVIDERS {
        for (i, r) in p.routes.iter().enumerate() {
            let test = record::latest(tests, p.id, r.way);
            let tested = test.map_or(String::new(), |t| format!(" Tested: {}.", t.line()));
            s += &format!(
                "| {} | {} | **{}** | {}{tested} |\n",
                if i == 0 { p.name } else { "" },
                r.way.label(),
                r.status(test).label(),
                r.explanation(test),
            );
        }
    }
    for p in PROVIDERS {
        let region = if p.region.is_empty() { "" } else { ", " };
        s += &format!("\n### {}\n\n", p.name);
        s += &format!(
            "{}{region}{}. Read on {}.\n\n",
            p.account, p.region, p.checked
        );
        for r in p.routes {
            let inputs: Vec<_> = r.way.inputs().iter().map(|i| i.label()).collect();
            let device = if r.device.is_empty() {
                "nothing more is published"
            } else {
                r.device
            };
            s += &format!("- **{}**, `{}`\n", r.way.label(), r.way.target());
            s += &format!("  - Runs in: {}. Needs: {device}.\n", r.way.runtime());
            s += &format!("  - Takes: {}.\n", inputs.join(", ").to_lowercase());
            s += &format!("  - Copy protection: {}\n", r.protection);
            for source in r.sources {
                let up = if source.url.contains("://") {
                    ""
                } else {
                    "../"
                };
                let (place, url, says) = (source.place(), source.url, source.says);
                s += &format!("  - [{place}]({up}{url}): {says}\n");
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn routes() -> impl Iterator<Item = (&'static Provider, &'static Route)> {
        PROVIDERS
            .iter()
            .flat_map(|p| p.routes.iter().map(move |r| (p, r)))
    }

    #[test]
    fn the_plans_services_are_all_there() {
        let names: Vec<_> = PROVIDERS.iter().map(|p| p.name).collect();
        assert_eq!(
            names,
            [
                "YouTube",
                "Netflix",
                "Crunchyroll",
                "Hulu",
                "Disney+",
                "Prime Video",
                "Twitch"
            ]
        );
        // CatTube stays the way to YouTube.
        assert_eq!(
            by_id("youtube").unwrap().routes[0].way,
            Way::Catos(CatosApp::CatTube)
        );
        for p in PROVIDERS {
            assert_eq!(by_item_id(&p.item_id()), Some(p));
            assert_eq!(PROVIDERS.iter().filter(|o| o.id == p.id).count(), 1);
            assert!(
                p.id.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
                "{} becomes part of a file name",
                p.id
            );
            assert!(!p.account.is_empty() && !p.blurb.is_empty(), "{}", p.id);
        }
        assert_eq!(by_item_id("netflix"), None);
        assert_eq!(by_item_id("catostv:service:nowhere"), None);
        assert_eq!(by_item_id("catostv:store:cattube"), None);
    }

    #[test]
    fn nothing_counts_as_working_without_a_record() {
        for (p, r) in routes() {
            let status = r.status(None);
            assert!(
                matches!(status, Status::Untested | Status::Blocked),
                "{} {status:?}",
                p.id
            );
            assert_eq!(status == Status::Blocked, r.blocked.is_some());
        }
        let status = |id: &str| by_id(id).unwrap().status(&[]);
        assert_eq!(status("disney-plus"), Status::Blocked);
        for id in [
            "youtube",
            "netflix",
            "crunchyroll",
            "hulu",
            "prime-video",
            "twitch",
        ] {
            assert_eq!(status(id), Status::Untested, "{id}");
        }
    }

    #[test]
    fn a_record_decides_unless_the_service_rules_it_out() {
        let t = Test::parse(&record::tests::complete()).unwrap();
        let netflix = by_id("netflix").unwrap();
        let [android, web] = netflix.routes else {
            panic!("two ways to Netflix")
        };
        assert_eq!(web.status(Some(&t)), Status::Verified);
        assert_eq!(android.status(Some(&t)), Status::Blocked);
        assert_eq!(netflix.status(std::slice::from_ref(&t)), Status::Verified);
        // The record is about Netflix's website and nothing else.
        for p in PROVIDERS.iter().filter(|p| p.id != "netflix") {
            assert_eq!(
                p.status(std::slice::from_ref(&t)),
                p.status(&[]),
                "{}",
                p.id
            );
        }
    }

    #[test]
    fn every_way_says_where_its_facts_come_from() {
        for (p, r) in routes() {
            let at = format!("{} {}", p.id, r.way.key());
            assert!(!r.sources.is_empty(), "{at}");
            for s in r.sources {
                let local = !s.url.contains("://");
                assert!(local || s.url.starts_with("https://"), "{at}: {}", s.url);
                assert!(!s.says.is_empty() && !s.place().is_empty(), "{at}");
            }
            // A blocked way gives the reason, an open one what to know.
            assert!(!r.explanation(None).is_empty(), "{at}");
            assert!(r.blocked.is_none() || r.note.is_empty(), "{at}");
        }
        for p in PROVIDERS {
            assert_eq!(p.checked.len(), 10, "{}", p.id);
        }
        let cattube = by_id("youtube").unwrap().routes[0].sources[0];
        assert_eq!(Some(cattube.url), CatosApp::CatTube.repository());
        let source = by_id("netflix").unwrap().routes[0].sources[0];
        assert_eq!(source.place(), "help.netflix.com");
        assert_eq!(L3.place(), "ANDROID.md");
    }

    #[test]
    fn what_our_own_guide_is_quoted_with_is_what_it_says() {
        let guide = include_str!("../../../../ANDROID.md");
        let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
        for (p, r) in routes() {
            for s in r.sources.iter().filter(|s| s.url == "ANDROID.md") {
                for quote in s.says.split('“').skip(1) {
                    let quote = quote.split('”').next().unwrap();
                    let quote = quote.trim_end_matches('.');
                    assert!(guide.contains(quote), "{}: {quote}", p.id);
                }
            }
        }
    }

    /// The page in the docs, its made part between two comments.
    /// `UPDATE_DOCS=1 cargo test -p catostv-core --lib the_page_in_the_docs`
    /// writes it again.
    #[test]
    fn the_page_in_the_docs_is_this_catalog() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let page = root.join("docs/STREAMING-SERVICES.md");
        let text = std::fs::read_to_string(&page).unwrap();
        let shipped = format!("target-root{}", record::SHIPPED_DIR);
        let (tests, problems) = record::load_from(&[root.join(shipped)]);
        assert_eq!(problems, Vec::<String>::new());
        let (start, end) = ("<!-- made from the catalog -->\n", "<!-- end -->\n");
        let (before, rest) = text.split_once(start).unwrap();
        let (made, after) = rest.split_once(end).unwrap();
        let want = format!("\n{}\n", markdown(&tests));
        if std::env::var_os("UPDATE_DOCS").is_some() {
            let text = format!("{before}{start}{want}{end}{after}");
            std::fs::write(&page, text).unwrap();
        } else {
            assert!(made == want, "docs/STREAMING-SERVICES.md is out of date");
        }
        // Everything a tester needs is explained.
        for step in record::Step::ALL {
            let line = format!("`{}`: {}", step.key(), step.means());
            assert!(text.contains(&line), "{line}");
        }
        for status in Status::ALL {
            assert!(text.contains(&format!("| **{}** | ", status.label())));
        }
    }

    #[test]
    fn only_official_packages_and_https_pages() {
        for (p, r) in routes() {
            match r.way {
                Way::AndroidTv { package } => {
                    assert!(crate::android::is_valid_package(package), "{package}");
                }
                Way::Website { url, .. } => {
                    assert!(url.starts_with("https://www."), "{url}");
                    assert!(url.ends_with(".com/") || url.ends_with(".tv/"), "{url}");
                }
                Way::Catos(_) => assert_eq!(p.id, "youtube"),
            }
            assert!(!r.way.inputs().is_empty());
        }
        for p in PROVIDERS {
            let mut keys: Vec<_> = p.routes.iter().map(|r| r.way.key()).collect();
            keys.dedup();
            assert_eq!(keys.len(), p.routes.len(), "{}: one of each way", p.id);
        }
    }

    #[test]
    fn the_status_words_are_the_plans() {
        assert_eq!(
            Status::ALL.map(Status::label),
            [
                "Verified",
                "Partially verified",
                "Blocked by provider/device requirements",
                "Untested"
            ]
        );
        // The best way counts for the service.
        assert!(Status::Verified > Status::Partly);
        assert!(Status::Partly > Status::Untested);
        assert!(Status::Untested > Status::Blocked);
    }
}
