//! A service's website as an app: full screen in Firefox, with a profile of
//! its own.
//!
//! The user adds it on the service's page in the Store; from then on it is an
//! app like any other (Home, Recents, Close, mouse mode). What is kept is only
//! which sites were added and whether the user allowed protected video
//! ([`Added`], in `ui.conf`). Everything else is made again at every start,
//! so an update can improve it.
//!
//! Tried with Firefox 162 on labwc:
//!
//! * the profile folder has to exist, else Firefox only says "Profile
//!   Missing";
//! * `--name` becomes the window's app id, which is how the shell finds it;
//! * in kiosk mode Firefox never shows its own question about protected
//!   video, so CatosTV asks it ([`Added::widevine`]);
//! * the first start shows Firefox's terms of use. They are the user's to
//!   accept, so nothing here skips them.
//!
//! The site is told the truth: no other user agent, no other platform.

use super::{Provider, Way, by_id};
use crate::apps::{AppEntry, AppSource};
use crate::desktop;
use crate::error::{Error, Result};
use std::path::{Path, PathBuf};

pub const BROWSER: &str = "firefox";

/// Pages are made for a desk; a TV is watched from the sofa. Every site is
/// shown half as large again: the layout of a 1280×720 window, still drawn
/// with every pixel the TV has.
const ZOOM_PERCENT: u32 = 150;

/// A website the user added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    /// A [`Provider::id`].
    pub id: String,
    /// The user agreed that Firefox may fetch Google's Widevine for it.
    pub widevine: bool,
}

impl Added {
    /// `netflix widevine`, `twitch`: as `ui.conf` keeps it.
    pub fn parse(v: &str) -> Option<Self> {
        let mut words = v.split_whitespace();
        let id = words.next()?;
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if id.len() > 64 || !id.chars().all(plain) {
            return None;
        }
        Some(Self {
            id: id.into(),
            widevine: words.next() == Some("widevine"),
        })
    }

    pub fn conf(&self) -> String {
        let word = if self.widevine { " widevine" } else { "" };
        format!("{}{word}", self.id)
    }
}

/// The app's id, and its window's.
pub fn app_id(id: &str) -> String {
    format!("web-{id}")
}

/// Where Firefox keeps this one site: its sign-in, its settings and, if
/// allowed, Widevine.
pub fn profile_dir(home: &Path, id: &str) -> PathBuf {
    home.join(".local/share/catostv/firefox").join(id)
}

/// The app for `provider`'s website; `None` when it has none or the service
/// rules it out.
pub fn entry(provider: &Provider, home: &Path) -> Option<AppEntry> {
    let route = provider.website().filter(|r| r.blocked.is_none())?;
    let Way::Website { url, .. } = route.way else {
        return None;
    };
    let id = app_id(provider.id);
    let profile = profile_dir(home, provider.id)
        .to_string_lossy()
        .into_owned();
    let argv = [
        BROWSER,
        "--kiosk",
        "--new-instance",
        "--name",
        &id,
        "--profile",
        &profile,
        url,
    ]
    .map(String::from);
    Some(AppEntry {
        name: provider.name.into(),
        subtitle: "Website".into(),
        // A letter: services' logos are theirs.
        icon: desktop::monogram(provider.name),
        accent: desktop::accent_for(provider.id).into(),
        command: desktop::join_command(&argv),
        singleton: true,
        icon_path: None,
        source: AppSource::Website {
            service: provider.id.into(),
        },
        id,
    })
}

/// The apps for the websites that were `added`, beside the `others`. One
/// that shares its name with another app (the same service on Android) says
/// which it is. An id this version doesn't know is left alone.
pub fn entries(added: &[Added], others: &[AppEntry], home: &Path) -> Vec<AppEntry> {
    added
        .iter()
        .filter_map(|a| entry(by_id(&a.id)?, home))
        .map(|mut app| {
            if others
                .iter()
                .any(|o| o.name.eq_ignore_ascii_case(&app.name))
            {
                app.name += " (web)";
            }
            app
        })
        .collect()
}

/// Firefox's settings for one site, applied at every start.
fn user_js(widevine: bool) -> String {
    let prefs: [(&str, String); 11] = [
        ("browser.shell.checkDefaultBrowser", "false".into()),
        ("browser.aboutwelcome.enabled", "false".into()),
        ("browser.sessionstore.resume_from_crash", "false".into()),
        ("browser.translations.automaticallyPopup", "false".into()),
        // Nobody was asked, so nothing is sent.
        ("datareporting.policy.dataSubmissionEnabled", "false".into()),
        ("datareporting.healthreport.uploadEnabled", "false".into()),
        // A TV is shared: no saved passwords or cards. The site's own
        // sign-in stays.
        ("signon.rememberSignons", "false".into()),
        (
            "extensions.formautofill.creditCards.enabled",
            "false".into(),
        ),
        // The next episode starts by itself.
        ("media.autoplay.default", "0".into()),
        ("ui.textScaleFactor", ZOOM_PERCENT.to_string()),
        // Protected video: Firefox leaves it off on Linux until somebody
        // agrees, and then fetches Widevine from Google itself.
        ("media.eme.enabled", widevine.to_string()),
    ];
    let mut s = String::from(
        "// Written by CatosTV before every start; changes here don't last.\n\
         // The site is not lied to: there is no user agent in this file.\n",
    );
    for (key, value) in prefs {
        s.push_str(&format!("user_pref(\"{key}\", {value});\n"));
    }
    s
}

/// Get the profile ready before Firefox starts.
pub fn prepare(home: &Path, added: &Added) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = known_profile(home, &added.id)?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    crate::key_mapper::write_atomic(&dir.join("user.js"), &user_js(added.widevine), 0o600)?;
    Ok(())
}

/// Take a site off this TV: its sign-in, settings and Widevine. The folder
/// is out of the way at once, so the site can be added again right after;
/// deleting it takes longer and is left to [`empty_trash`].
pub fn forget(home: &Path, id: &str) -> Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let profile = known_profile(home, id)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let aside = profile.with_file_name(format!("{REMOVED}{id}-{now}"));
    gone_is_fine(std::fs::rename(profile, aside))
}

/// Delete what [`forget`] put aside, also before a crash or a power cut.
pub fn empty_trash(home: &Path) -> Result<()> {
    for dir in removed(home) {
        gone_is_fine(std::fs::remove_dir_all(dir))?;
    }
    Ok(())
}

/// How a profile that was put aside starts. No service's id has a dot.
const REMOVED: &str = ".removed-";

fn removed(home: &Path) -> Vec<PathBuf> {
    let all = std::fs::read_dir(profile_dir(home, ""))
        .into_iter()
        .flatten();
    all.filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(REMOVED))
        .map(|e| e.path())
        .collect()
}

fn gone_is_fine(r: std::io::Result<()>) -> Result<()> {
    match r {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// The profile of a site from the catalog, never another folder.
fn known_profile(home: &Path, id: &str) -> Result<PathBuf> {
    by_id(id)
        .filter(|p| p.website().is_some())
        .map(|p| profile_dir(home, p.id))
        .ok_or_else(|| Error::msg(format!("no website called {id}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::PROVIDERS;
    use crate::testutil::TempDir;

    fn added(id: &str, widevine: bool) -> Added {
        Added {
            id: id.into(),
            widevine,
        }
    }

    #[test]
    fn what_ui_conf_keeps() {
        for (text, want) in [
            ("netflix widevine", Some(added("netflix", true))),
            ("twitch", Some(added("twitch", false))),
            // A service of another version: kept, not shown.
            ("something-new", Some(added("something-new", false))),
            ("", None),
            ("../youtube", None),
            ("Netflix", None),
        ] {
            assert_eq!(Added::parse(text), want, "{text}");
            if let Some(a) = want {
                assert_eq!(a.conf(), text);
            }
        }
    }

    #[test]
    fn the_app_starts_firefox_on_the_official_page() {
        let home = Path::new("/home/catostv");
        let app = entry(by_id("netflix").unwrap(), home).unwrap();
        assert_eq!(
            app.argv().unwrap(),
            [
                "firefox",
                "--kiosk",
                "--new-instance",
                "--name",
                "web-netflix",
                "--profile",
                "/home/catostv/.local/share/catostv/firefox/netflix",
                "https://www.netflix.com/"
            ]
        );
        assert_eq!((app.id.as_str(), app.icon.as_str()), ("web-netflix", "N"));
        assert!(app.singleton && app.icon_path.is_none());
    }

    #[test]
    fn a_site_the_service_rules_out_cannot_be_added() {
        let home = Path::new("/home/catostv");
        for p in PROVIDERS {
            let open = p.website().is_some_and(|r| r.blocked.is_none());
            assert_eq!(entry(p, home).is_some(), open, "{}", p.id);
        }
        assert!(entry(by_id("disney-plus").unwrap(), home).is_none());
        assert!(entry(by_id("hulu").unwrap(), home).is_none());
        // Somebody wrote it into the file by hand: still nothing.
        assert!(entries(&[added("hulu", true)], &[], home).is_empty());
    }

    #[test]
    fn two_apps_never_share_a_name() {
        let home = Path::new("/home/catostv");
        let list = [
            added("netflix", true),
            added("something-new", false),
            added("twitch", false),
        ];
        let names = |others: &[AppEntry]| -> Vec<String> {
            entries(&list, others, home)
                .into_iter()
                .map(|a| a.name)
                .collect()
        };
        assert_eq!(names(&[]), ["Netflix", "Twitch"]);
        let mut android = entry(by_id("twitch").unwrap(), home).unwrap();
        android.id = "android-tv-twitch-android-app".into();
        android.name = "twitch".into();
        assert_eq!(names(&[android]), ["Netflix", "Twitch (web)"]);
    }

    #[test]
    fn protected_video_only_with_consent() {
        assert!(user_js(false).contains("user_pref(\"media.eme.enabled\", false);"));
        assert!(user_js(true).contains("user_pref(\"media.eme.enabled\", true);"));
        for js in [user_js(false), user_js(true)] {
            // No disguise, and nobody's terms accepted for them.
            for word in [
                "useragent",
                "platform",
                "termsofuse",
                "preonboarding",
                "BypassNotification",
                "widevinecdm",
            ] {
                assert!(!js.contains(word), "{word}");
            }
            assert_eq!(js.matches("user_pref(").count(), 11);
            assert!(js.lines().skip(2).all(|l| l.ends_with(");")), "{js}");
        }
    }

    #[test]
    fn a_profile_is_made_kept_and_forgotten() {
        use std::os::unix::fs::PermissionsExt;
        let t = TempDir::new("website");
        let home = t.path();
        let dir = profile_dir(home, "netflix");
        let js = || std::fs::read_to_string(dir.join("user.js")).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

        prepare(home, &added("netflix", false)).unwrap();
        assert_eq!(mode(&dir), 0o700, "a sign-in is private");
        assert!(js().contains("eme.enabled\", false"));
        // The next start: what the site stored stays, the settings follow.
        t.write(
            ".local/share/catostv/firefox/netflix/cookies.sqlite",
            "signed in",
        );
        prepare(home, &added("netflix", true)).unwrap();
        assert!(js().contains("eme.enabled\", true"));
        assert!(dir.join("cookies.sqlite").exists());

        // The cast receiver's profile and everything else stay out of reach.
        let cast = t.write(".local/share/catostv/firefox/youtube/user.js", "cast");
        for id in ["youtube", "..", "", "../..", "nowhere"] {
            assert!(forget(home, id).is_err(), "{id:?}");
            assert!(prepare(home, &added(id, false)).is_err(), "{id:?}");
        }
        forget(home, "netflix").unwrap();
        assert!(!dir.exists() && cast.exists());
        // Added again before the old one is deleted: signed out.
        prepare(home, &added("netflix", true)).unwrap();
        assert!(dir.exists() && !dir.join("cookies.sqlite").exists());
        forget(home, "netflix").unwrap();
        assert_eq!(removed(home).len(), 2);
        empty_trash(home).unwrap();
        assert!(removed(home).is_empty() && cast.exists());
        // Nothing there: nothing to do.
        forget(home, "netflix").unwrap();
        empty_trash(home).unwrap();
    }
}
