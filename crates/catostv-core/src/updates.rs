//! Settings → Updates (docs/UPDATES.md).
//!
//! The address in [`CONFIG`] gives GitHub's list of releases, or a
//! **manifest** (JSON) itself. A release that TVs can update to brings one:
//!
//! ```json
//! {"version": "0.5.0", "edition": "wii", "archive_date": "2026/10/15",
//!  "notes": ["Recents shows what each app was doing", "…"],
//!  "package": {"url": "https://…/catostv-0.5.0.tar.zst",
//!              "sha256": "<64 hex digits>"}}
//! ```
//!
//! and `manifest.json.sig`, a detached GnuPG signature by the key in
//! [`KEYRING`]. `archive_date` pins every Arch package to that day of the
//! Arch Linux Archive, so each CatosTV version runs exactly the packages it
//! was tested with. The interface only *checks* (this module, as the TV
//! account); installing is the root unit [`INSTALL_UNIT`], which downloads
//! and verifies everything again itself and never uses files the interface
//! fetched. It puts the new version together next to the running one; the
//! next start takes it.
//!
//! A release of another `edition` than the one in [`CONFIG`] is never
//! installed over this one.

use crate::mpv::{Json, parse_json};
use crate::process::{Cmd, Runner};
use std::path::Path;
use std::time::Duration;

/// `url = https://api.github.com/repos/…/releases`, or the address of a
/// manifest. No file or no URL: "Updates aren't set up yet".
pub const CONFIG: &str = "/etc/catostv/updates.conf";
/// The key releases are signed with (a GnuPG keyring with the public key
/// only).
pub const KEYRING: &str = "/usr/share/catostv/releases.gpg";
pub const INSTALL_UNIT: &str = "catostv-update.service";
/// Makes the next start take the other version on the disk.
pub const BACK_UNIT: &str = "catostv-update-back.service";
/// "<phase>\t<what>\t<detail>" from the install unit, see [`parse_state`].
pub const STATE: &str = "/run/catostv/update-state";
/// The versions on the disk, see [`Versions`].
pub const VERSIONS: &str = "/var/lib/catostv/versions.txt";
/// Comes after the version the edition is based on: 1.0.3.21-wii.2.
const EDITION_SUFFIX: &str = "wii.";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Manifest {
    pub version: String,
    /// Which CatosTV this is a release of; the original names none.
    pub edition: String,
    /// "YYYY/MM/DD" on archive.archlinux.org.
    pub archive_date: String,
    pub notes: Vec<String>,
    pub package_url: String,
    pub package_sha256: String,
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// No address configured, or no signing key installed.
    NotSetUp,
    /// The newest release is the running one (or older); its manifest
    /// (for "What's new in this version").
    UpToDate(Manifest),
    Available(Manifest),
    /// Newer, but of another edition: it would replace this one and take
    /// what it adds away.
    Other(Manifest),
    /// No release has a manifest.
    Nothing,
}

/// The install unit's progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallState {
    /// What it is doing ([`step`]), and how far that is in percent.
    Running(String, Option<u8>),
    /// The next start takes this version.
    Ready(String),
    /// This version is the newest.
    Done(String),
    /// Why, in English, and what stands for its "%1".
    Failed(String, String),
}

pub fn parse_state(s: &str) -> Option<InstallState> {
    let mut fields = s.lines().next()?.split('\t').map(str::to_string);
    let phase = fields.next()?;
    let (what, detail) = (
        fields.next().unwrap_or_default(),
        fields.next().unwrap_or_default(),
    );
    match phase.as_str() {
        "running" => Some(InstallState::Running(what, detail.parse().ok())),
        "ready" => Some(InstallState::Ready(what)),
        "done" => Some(InstallState::Done(what)),
        "failed" => Some(InstallState::Failed(what, detail)),
        _ => None,
    }
}

pub fn read_state() -> Option<InstallState> {
    parse_state(&std::fs::read_to_string(STATE).ok()?)
}

/// What `update` and `system-update` call their steps, in words.
pub fn step(what: &str) -> &'static str {
    match what {
        "check" => "Looking for the newest version",
        "fetch" => "Downloading the new version",
        "download" => "Downloading system packages",
        "install" => "Putting the new version together",
        "finish" => "Finishing",
        _ => "Getting ready",
    }
}

/// The versions on the disk beside the running one, from "<what> =
/// <version>" lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Versions {
    /// Ran well before; the TV can return to it.
    pub other: Option<String>,
    /// Put together; the next start takes it.
    pub ready: Option<String>,
    /// Didn't start, and is gone.
    pub failed: Option<String>,
}

/// For the interface of version `running`. Just after a start with another
/// one, the text can still be from before.
pub fn parse_versions(text: &str, running: &str) -> Versions {
    if config_value(text, "running").as_deref() != Some(running) {
        return Versions::default();
    }
    Versions {
        other: config_value(text, "other"),
        ready: config_value(text, "ready"),
        failed: config_value(text, "failed"),
    }
}

pub fn read_versions() -> Versions {
    let text = std::fs::read_to_string(VERSIONS).unwrap_or_default();
    parse_versions(&text, crate::env::version())
}

/// What there is to say about the versions, once: that another one runs now,
/// or that one didn't start. In English, and what stands for its "%1". The
/// file `told` remembers it.
pub fn word_about(
    running: &str,
    versions: &Versions,
    told: &Path,
) -> Option<(&'static str, String)> {
    let before = std::fs::read_to_string(told).unwrap_or_default();
    let before = before.trim_end();
    let (ran, failed) = before.split_once(' ').unwrap_or((before, ""));
    let word = match &versions.failed {
        Some(v) if v != failed => Some(("Version %1 didn't start. The TV went back", v.clone())),
        // (Without a file: an installation, or the first version with this.)
        _ if ran != running && (versions.other.is_some() || !ran.is_empty()) => {
            Some(("CatosTV %1 is running now", running.to_string()))
        }
        _ => None,
    };
    let now = format!("{running} {}", versions.failed.as_deref().unwrap_or(""));
    if word.is_some() || (!ran.is_empty() && now.trim_end() != before) {
        let _ = std::fs::write(told, now);
    }
    word
}

/// Whether the state was written after `asked`, so belongs to what was asked
/// for then.
pub fn state_is_since(asked: std::time::SystemTime) -> bool {
    std::fs::metadata(STATE)
        .and_then(|m| m.modified())
        .is_ok_and(|written| written >= asked)
}

fn config_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().to_string())
        })
}

/// The manifest address from the config text.
pub fn parse_config(text: &str) -> Option<String> {
    config_value(text, "url").filter(|u| u.starts_with("https://") || u.starts_with("http://"))
}

/// Which CatosTV this TV runs, from the config text; empty for the original.
pub fn parse_edition(text: &str) -> String {
    config_value(text, "edition").unwrap_or_default()
}

fn is_archive_date(s: &str) -> bool {
    let p: Vec<&str> = s.split('/').collect();
    p.len() == 3
        && p[0].len() == 4
        && p[1].len() == 2
        && p[2].len() == 2
        && p.iter().all(|x| x.chars().all(|c| c.is_ascii_digit()))
}

fn is_version(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && s.chars().next().is_some_and(|c| c.is_ascii_digit())
}

/// Parse and check a manifest; `None` if anything is missing or malformed.
pub fn parse_manifest(text: &str) -> Option<Manifest> {
    let j = parse_json(text)?;
    let s = |v: Option<&Json>| v.and_then(Json::as_str).map(str::to_string);
    let pkg = j.get("package")?;
    let m = Manifest {
        version: s(j.get("version"))?,
        edition: s(j.get("edition")).unwrap_or_default(),
        archive_date: s(j.get("archive_date"))?,
        notes: j
            .get("notes")
            .and_then(Json::as_arr)
            .map(|a| {
                a.iter()
                    .filter_map(|n| n.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        package_url: s(pkg.get("url"))?,
        package_sha256: s(pkg.get("sha256"))?.to_ascii_lowercase(),
    };
    let ok = is_version(&m.version)
        && is_archive_date(&m.archive_date)
        && (m.package_url.starts_with("https://") || m.package_url.starts_with("http://"))
        && m.package_sha256.len() == 64
        && m.package_sha256.chars().all(|c| c.is_ascii_hexdigit());
    ok.then_some(m)
}

/// To compare versions by: the numbers part by part, then this edition's own
/// ("-wii.2"). Any other suffix ("-dev", "-rc1") comes before none.
fn version_key(v: &str) -> (Vec<u64>, i64) {
    let (numbers, suffix) = v.split_once('-').unwrap_or((v, ""));
    let mut numbers: Vec<u64> = numbers.split('.').map(|n| n.parse().unwrap_or(0)).collect();
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    let edition = suffix.strip_prefix(EDITION_SUFFIX);
    let edition = edition.and_then(|n| n.parse::<u32>().ok()).map(i64::from);
    (
        numbers,
        edition.unwrap_or(if suffix.is_empty() { 0 } else { -1 }),
    )
}

pub fn newer(candidate: &str, current: &str) -> bool {
    version_key(candidate) > version_key(current)
}

/// Whether that version can bring the TV back to this one by itself. The ones
/// before know nothing of a second version on the disk.
pub fn has_this_page(version: &str) -> bool {
    !newer("1.0.3.21-wii.2", version)
}

/// What a release is to a TV that runs this version of `edition`.
fn compare(m: Manifest, edition: &str) -> Check {
    if !newer(&m.version, crate::env::version()) {
        Check::UpToDate(m)
    } else if m.edition == edition {
        Check::Available(m)
    } else {
        Check::Other(m)
    }
}

/// pacman's mirror list for one day of the Arch Linux Archive.
pub fn archive_mirrorlist(date: &str) -> String {
    format!(
        "# CatosTV: packages as of {date} (Arch Linux Archive), set by the updater.\n\
         Server = https://archive.archlinux.org/repos/{date}/$repo/os/$arch\n"
    )
}

/// The packages every release needs (`catostv-diag packages`), one per
/// line. Shipped in each update so the updater and the installer can add
/// what a newer version needs (`pacman -S --needed`).
pub const PACKAGES_FILE: &str = "/usr/share/catostv/packages.txt";

/// The newest release in GitHub's list (see [`CONFIG`]) that TVs can update
/// to: where its manifest and the signature are. `None`: no release has one.
/// An answer that is no list is the manifest itself.
fn manifest_address(answer: &str, url: &str) -> Option<(String, String)> {
    let Some(Json::Arr(releases)) = parse_json(answer) else {
        return Some((url.to_string(), format!("{url}.sig")));
    };
    let mut newest: Option<(&str, (String, String))> = None;
    for release in &releases {
        let asset = |name: &str| {
            let assets = release.get("assets").and_then(Json::as_arr)?;
            let is = |a: &&Json| a.get("name").and_then(Json::as_str) == Some(name);
            let found = assets.iter().find(is)?.get("browser_download_url")?;
            found.as_str().map(str::to_string)
        };
        let tag = release.get("tag_name").and_then(Json::as_str);
        let tag = tag.unwrap_or_default().trim_start_matches('v');
        if let (Some(manifest), Some(sig)) = (asset("manifest.json"), asset("manifest.json.sig"))
            && newest.as_ref().is_none_or(|(best, _)| newer(tag, best))
        {
            newest = Some((tag, (manifest, sig)));
        }
    }
    newest.map(|(_, addresses)| addresses)
}

/// Fetch the newest manifest and its signature into `dir`, verify it with
/// `keyring` and parse it. `None`: there is no release with one. Runs `curl`
/// and `gpgv`.
fn fetch_verified(
    r: &mut dyn Runner,
    url: &str,
    keyring: &str,
    dir: &Path,
) -> Result<Option<Manifest>, String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut fetch = |url: &str, name: &str| {
        let to = dir.join(name);
        let out = r
            .run(
                &Cmd::new("curl")
                    .args(["-fsSL", "--max-filesize", "4194304", "-o"])
                    .arg(to.to_string_lossy().to_string())
                    .arg(url)
                    .timeout(Duration::from_secs(30)),
            )
            .map_err(|e| e.to_string())?;
        if out.success() {
            Ok(to)
        } else {
            Err("Can't reach the update server".to_string())
        }
    };
    let answer = std::fs::read_to_string(fetch(url, "answer.json")?).map_err(|e| e.to_string())?;
    let Some((man, sig)) = manifest_address(&answer, url) else {
        return Ok(None);
    };
    let man = fetch(&man, "manifest.json")?;
    let sig = fetch(&sig, "manifest.json.sig")?;
    let out = r
        .run(
            &Cmd::new("gpgv")
                .args(["--keyring", keyring])
                .arg(sig.to_string_lossy().to_string())
                .arg(man.to_string_lossy().to_string())
                .timeout(Duration::from_secs(20)),
        )
        .map_err(|e| e.to_string())?;
    if !out.success() {
        return Err("The update isn't signed by this CatosTV's maker".into());
    }
    let text = std::fs::read_to_string(&man).map_err(|e| e.to_string())?;
    let m = parse_manifest(&text).ok_or("The update information is damaged")?;
    let _ = std::fs::remove_dir_all(dir);
    Ok(Some(m))
}

/// What the newest release is to this TV. Runs `curl` and `gpgv`; call from
/// a worker thread.
pub fn check(r: &mut dyn Runner) -> Result<Check, String> {
    let conf = std::fs::read_to_string(CONFIG).unwrap_or_default();
    let Some(url) = parse_config(&conf) else {
        return Ok(Check::NotSetUp);
    };
    if !Path::new(KEYRING).exists() {
        return Ok(Check::NotSetUp);
    }
    let dir = crate::env::runtime_dir().join("catostv-update-check");
    let newest = fetch_verified(r, &url, KEYRING, &dir)?;
    Ok(newest.map_or(Check::Nothing, |m| compare(m, &parse_edition(&conf))))
}

/// For the installer, which goes by a release of its own edition only: the
/// day of another one's packages isn't what this edition was tested with.
fn of_edition(m: Option<Manifest>, edition: &str) -> Result<Manifest, String> {
    m.filter(|m| m.edition == edition)
        .ok_or_else(|| "no release of this edition".into())
}

/// The day of the Arch Linux Archive a live ISO was built from (written by
/// scripts/build-iso.sh): the installer's pin when the update server
/// cannot be reached or has no release of this edition.
pub const LIVE_ARCHIVE_DATE: &str = "/usr/share/catostv/archive-date";

/// What [`prepare_live`] did, for the install log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prepared {
    /// Pinned to the newest release's day; `Some(version)` if that release
    /// is newer than the ISO and its files replaced the ISO's.
    Release(String, Option<String>),
    /// Server unreachable or unverifiable, or no release of this edition:
    /// pinned to the ISO's own day.
    IsoDate(String, String),
    /// Nothing to pin to: the fastest current mirrors (reflector).
    Mirrors(String),
}

fn archive_day_exists(r: &mut dyn Runner, date: &str) -> bool {
    r.run(
        &Cmd::new("curl")
            .args(["-fsI", "-o", "/dev/null"])
            .arg(format!(
                "https://archive.archlinux.org/repos/{date}/core/os/x86_64/"
            ))
            .timeout(Duration::from_secs(20)),
    )
    .is_ok_and(|o| o.success())
}

/// Before the installer downloads anything (live ISO, as root): ask the
/// update server, with the address and key the ISO would install, for
/// the newest release, so a new TV starts on it:
///
/// 1. pin pacman (`/etc/pacman.d/mirrorlist`, which pacstrap copies into
///    the new system) to that release's day of the Arch Linux Archive;
/// 2. if the release is newer than the ISO, download its package (checked
///    against the signed SHA-256) and put its binaries and files where the
///    installer copies them from.
///
/// Without a verified answer, or with a release of another edition: the ISO's
/// own day, else the fastest mirrors.
pub fn prepare_live(r: &mut dyn Runner) -> Prepared {
    use crate::install::{LIVE_BIN_DIR, OVERLAY_DIR, reflector_cmd};
    let ok = |o: &crate::Result<crate::process::Output>| o.as_ref().is_ok_and(|o| o.success());
    let pin =
        |date: &str| std::fs::write("/etc/pacman.d/mirrorlist", archive_mirrorlist(date)).is_ok();
    let conf = std::fs::read_to_string(format!("{OVERLAY_DIR}{CONFIG}")).unwrap_or_default();
    let keyring = format!("{OVERLAY_DIR}{KEYRING}");
    let dir = Path::new("/tmp/catostv-release");
    let release = match parse_config(&conf) {
        Some(url) if Path::new(&keyring).exists() => fetch_verified(r, &url, &keyring, dir)
            .and_then(|m| of_edition(m, &parse_edition(&conf))),
        _ => Err("updates aren't set up in this ISO".into()),
    };
    let why = match release {
        Ok(m) if archive_day_exists(r, &m.archive_date) && pin(&m.archive_date) => {
            if !newer(&m.version, crate::env::version()) {
                return Prepared::Release(m.archive_date, None);
            }
            let pkg = "/tmp/catostv-release.tar.zst";
            let stage = "/tmp/catostv-release-stage";
            let fetched = ok(&r.run(
                &Cmd::new("curl")
                    .args(["-fsSL", "--max-filesize", "1073741824", "-o", pkg])
                    .arg(&m.package_url)
                    .timeout(Duration::from_secs(1800)),
            ));
            let sum = r
                .run(&Cmd::new("sha256sum").arg(pkg))
                .ok()
                .map(|o| o.stdout.split_whitespace().next().unwrap_or("").to_string());
            let _ = std::fs::remove_dir_all(stage);
            let unpacked = fetched
                && sum.as_deref() == Some(m.package_sha256.as_str())
                && std::fs::create_dir_all(stage).is_ok()
                && ok(&r.run(&Cmd::new("bsdtar").args(["-xf", pkg, "-C", stage])));
            let swapped = unpacked
                && ok(&r.run(&Cmd::new("sh").args([
                    "-c",
                    &format!(
                        "set -e; for b in {stage}/bin/catostv-*; do \
                         install -m755 \"$b\" {LIVE_BIN_DIR}/; done; \
                         rm -rf {OVERLAY_DIR}.new; cp -a {stage}/root {OVERLAY_DIR}.new; \
                         rm -rf {OVERLAY_DIR}; mv {OVERLAY_DIR}.new {OVERLAY_DIR}"
                    ),
                ])));
            let _ = std::fs::remove_file(pkg);
            let _ = std::fs::remove_dir_all(stage);
            // Not swapped: the ISO's own files, still on the release's day.
            return Prepared::Release(m.archive_date, swapped.then_some(m.version));
        }
        Ok(m) => format!("no archive snapshot for {}", m.archive_date),
        Err(e) => e,
    };
    let iso_date = std::fs::read_to_string(LIVE_ARCHIVE_DATE)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if is_archive_date(&iso_date) && archive_day_exists(r, &iso_date) && pin(&iso_date) {
        return Prepared::IsoDate(iso_date, why);
    }
    let _ = r.run(&reflector_cmd());
    Prepared::Mirrors(why)
}

/// Release notes to show on the Updates page: the available version's,
/// or, when up to date, the running version's own (`None` when the
/// server's newest is older than this build).
pub fn shown_notes(check: &Check) -> Option<(&str, &[String])> {
    match check {
        Check::Available(m) => Some((&m.version, &m.notes)),
        Check::UpToDate(m) if m.version == crate::env::version() => Some((&m.version, &m.notes)),
        _ => None,
    }
}

/// Start the install unit (polkit lets the TV account start exactly these).
pub fn install_cmd() -> Cmd {
    Cmd::new("systemctl").args(["--no-ask-password", "start", "--no-block", INSTALL_UNIT])
}

/// The next start takes the other version on the disk. Ends when that is
/// written down.
pub fn back_cmd() -> Cmd {
    Cmd::new("systemctl").args(["--no-ask-password", "start", BACK_UNIT])
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{"version": "0.5.0", "archive_date": "2026/10/15",
        "notes": ["Recents previews", "Debug page"],
        "package": {"url": "https://example.org/catostv-0.5.0.tar.zst",
                    "sha256": "AB12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12"}}"#;

    #[test]
    fn manifests_are_checked() {
        let m = parse_manifest(GOOD).unwrap();
        assert_eq!(m.version, "0.5.0");
        assert_eq!(m.notes.len(), 2);
        assert!(m.package_sha256.starts_with("ab12"));
        for bad in [
            GOOD.replace("2026/10/15", "2026-10-15"),
            GOOD.replace("\"0.5.0\"", "\"../x\""),
            GOOD.replace("https://example.org", "file:///etc"),
            GOOD.replace("AB12ab12", "zz"),
            "{}".to_string(),
        ] {
            assert!(parse_manifest(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn versions_compare() {
        // As in tests/update.py.
        let order = [
            "0.9.9",
            "1.0.3.21-dev",
            "1.0.3.21",
            "1.0.3.21-wii.1",
            "1.0.3.21-wii.2",
            "1.0.3.21-wii.10",
            "1.0.3.22-rc.9",
            "1.0.3.22",
            "1.1",
        ];
        for (i, a) in order.iter().enumerate() {
            for (j, b) in order.iter().enumerate() {
                assert_eq!(newer(a, b), i > j, "{a} and {b}");
            }
        }
        assert!(!newer("1.1", "1.1.0") && !newer("1.1.0", "1.1"));
    }

    #[test]
    fn who_has_this_page() {
        // 1.0.3.21-wii.1 calls itself 1.0.3.21.
        for v in ["1.0.3.21", "1.0.3.21-wii.1", "1.0.3.20"] {
            assert!(!has_this_page(v), "{v}");
        }
        for v in ["1.0.3.21-wii.2", "1.0.3.21-wii.3", "1.0.3.22"] {
            assert!(has_this_page(v), "{v}");
        }
        assert!(has_this_page(crate::env::version()));
    }

    #[test]
    fn the_newest_release_that_has_a_manifest() {
        let release = |version: &str, files: &[&str]| {
            let assets: Vec<String> = files
                .iter()
                .map(|f| {
                    format!(
                        r#"{{"name": "{f}", "browser_download_url": "https://x/{version}/{f}"}}"#
                    )
                })
                .collect();
            format!(
                r#"{{"tag_name": "v{version}", "body": "what\u00b4s \"new\"\r\n", "assets": [{}]}}"#,
                assets.join(",")
            )
        };
        let both = ["catostv.iso", "manifest.json", "manifest.json.sig"];
        let list = format!(
            "[{},{},{},{}]",
            release("3.0", &["catostv.iso", "manifest.json"]),
            release("1.0-wii.2", &both),
            release("1.0-wii.10", &both),
            release("1.0-wii.9", &both),
        );
        assert_eq!(
            manifest_address(&list, "https://api"),
            Some((
                "https://x/1.0-wii.10/manifest.json".into(),
                "https://x/1.0-wii.10/manifest.json.sig".into()
            ))
        );
        for none in ["[]", r#"[{"tag_name": "v1"}]"#, r#"[{"assets": 5}, 3]"#] {
            assert_eq!(manifest_address(none, "https://api"), None);
        }
        assert_eq!(
            manifest_address(GOOD, "https://x/m.json"),
            Some(("https://x/m.json".into(), "https://x/m.json.sig".into()))
        );
    }

    #[test]
    fn config_state_and_mirrorlist() {
        assert_eq!(
            parse_config("# x\nurl = https://u.example/m.json\n").as_deref(),
            Some("https://u.example/m.json")
        );
        assert_eq!(parse_config("url = ftp://x"), None);
        assert_eq!(parse_config(""), None);
        assert_eq!(
            parse_state("running\tdownload\t34\n"),
            Some(InstallState::Running("download".into(), Some(34)))
        );
        assert_eq!(
            parse_state("running\tcheck\t\n"),
            Some(InstallState::Running("check".into(), None))
        );
        assert_eq!(
            parse_state("ready\t0.5.0\t"),
            Some(InstallState::Ready("0.5.0".into()))
        );
        assert_eq!(
            parse_state("failed\t%1 GB are needed\t3.4\n"),
            Some(InstallState::Failed(
                "%1 GB are needed".into(),
                "3.4".into()
            ))
        );
        assert_eq!(parse_state("done"), Some(InstallState::Done("".into())));
        assert_eq!(parse_state("weird"), None);
        let text = "running = 1.1\nother = 1.0\nfailed = 1.2\n";
        assert_eq!(
            parse_versions(text, "1.1"),
            Versions {
                other: Some("1.0".into()),
                ready: None,
                failed: Some("1.2".into())
            }
        );
        // From before this start.
        assert_eq!(parse_versions(text, "1.0"), Versions::default());
        assert_eq!(parse_versions("", "1.0"), Versions::default());
        assert!(
            archive_mirrorlist("2026/10/15")
                .contains("Server = https://archive.archlinux.org/repos/2026/10/15/$repo/os/$arch")
        );
    }

    #[test]
    fn a_release_of_another_edition_is_never_an_update() {
        assert_eq!(
            parse_edition("# which\nedition = wii\nurl = https://x"),
            "wii"
        );
        assert_eq!(parse_edition("url = https://x/m.json\n#edition = no"), "");
        let named = GOOD.replacen('{', r#"{"edition": "wii", "#, 1);
        assert_eq!(parse_manifest(&named).unwrap().edition, "wii");
        // The original CatosTV's releases name none.
        assert_eq!(parse_manifest(GOOD).unwrap().edition, "");

        let what = |version: &str, edition: &str, ours: &str| {
            let release = Manifest {
                version: version.into(),
                edition: edition.into(),
                ..parse_manifest(GOOD).unwrap()
            };
            match compare(release, ours) {
                Check::Available(_) => "update",
                Check::Other(_) => "another edition",
                _ => "nothing new",
            }
        };
        assert_eq!(what("999", "", ""), "update");
        assert_eq!(what("999", "wii", "wii"), "update");
        assert_eq!(what("999", "", "wii"), "another edition");
        assert_eq!(what("999", "wii", ""), "another edition");
        for edition in ["", "wii"] {
            assert_eq!(what(crate::env::version(), edition, "wii"), "nothing new");
            // The installer goes by a release of its own edition only: another
            // one's day of the archive isn't what this one was tested with.
            let m = Manifest {
                edition: edition.into(),
                ..Manifest::default()
            };
            assert_eq!(of_edition(Some(m), "wii").is_ok(), edition == "wii");
        }
        assert!(of_edition(None, "wii").is_err());
        assert_eq!(
            shown_notes(&compare(
                Manifest {
                    version: "999".into(),
                    ..parse_manifest(GOOD).unwrap()
                },
                "wii"
            )),
            None,
            "not news about this one"
        );
    }

    #[test]
    fn another_version_is_told_once() {
        let dir = crate::testutil::TempDir::new("told");
        let told = dir.path().join("told");
        let some = |v: &str| Some(v.to_string());
        let none = Versions::default();
        let other = |v: &str| Versions {
            other: some(v),
            ..Versions::default()
        };
        let word = |running: &str, versions: &Versions| {
            word_about(running, versions, &told).map(|(text, v)| text.replace("%1", &v))
        };
        // Just installed. Then the next version, whose interface starts
        // before it is written down what is on the disk.
        assert_eq!(word("1.0", &none), None);
        assert_eq!(word("1.1", &none), None);
        assert_eq!(
            word("1.1", &other("1.0")),
            some("CatosTV 1.1 is running now")
        );
        assert_eq!(word("1.1", &other("1.0")), None);
        // One that fails.
        let failed = Versions {
            failed: some("1.2"),
            ..Versions::default()
        };
        assert_eq!(
            word("1.1", &failed),
            some("Version 1.2 didn't start. The TV went back")
        );
        assert_eq!(word("1.1", &failed), None);
        // Another try, which fails too.
        assert_eq!(word("1.1", &none), None);
        assert!(word("1.1", &failed).is_some());
        // And going back.
        assert_eq!(
            word("1.0", &other("1.1")),
            some("CatosTV 1.0 is running now")
        );
        assert_eq!(word("1.0", &other("1.1")), None);
    }

    /// The root program finds and checks the release again by itself, in
    /// Python.
    #[test]
    fn the_root_part_checks_for_itself() {
        let test = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/update.py");
        let out = std::process::Command::new("python3")
            .args(["-I", "-B", test])
            .output()
            .expect("python3");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && said.contains("OK"), "{said}");
    }
}
