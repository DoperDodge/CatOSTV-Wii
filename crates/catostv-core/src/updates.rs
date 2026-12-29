//! Settings → Updates.
//!
//! A release is described by a signed **manifest** (JSON) at the address in
//! [`CONFIG`]:
//!
//! ```json
//! {"version": "0.5.0", "archive_date": "2026/10/15",
//!  "notes": ["Recents shows what each app was doing", "…"],
//!  "package": {"url": "https://…/catostv-0.5.0.tar.zst",
//!              "sha256": "<64 hex digits>"}}
//! ```
//!
//! next to `manifest.json.sig`, a detached GnuPG signature by the key in
//! [`KEYRING`]. `archive_date` pins every Arch package to that day of the
//! Arch Linux Archive, so each CatosTV version runs exactly the packages it
//! was tested with. The interface only *checks* (this module, as the TV
//! account); installing is the root unit [`INSTALL_UNIT`], which downloads
//! and verifies everything again itself and never uses files the interface
//! fetched.
//!
//! A fork's manifests also say `"edition"`, the name in its [`CONFIG`]: a
//! release of another edition is never installed over it.

use crate::mpv::{Json, parse_json};
use crate::process::{Cmd, Runner};
use std::path::Path;
use std::time::Duration;

/// `url = https://example.org/catostv/stable/manifest.json`. No file or no
/// URL: "Updates aren't set up yet".
pub const CONFIG: &str = "/etc/catostv/updates.conf";
/// The release signing key (a GnuPG keyring with the public key only).
pub const KEYRING: &str = "/usr/share/catostv/updates.gpg";
pub const INSTALL_UNIT: &str = "catostv-update.service";
/// "<phase>\t<detail>" written by the install unit: `running`, `done`
/// (detail = new version) or `failed` (detail = reason).
pub const STATE: &str = "/run/catostv/update-state";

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
}

/// The install unit's progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallState {
    Running(String),
    Done(String),
    Failed(String),
}

pub fn parse_state(s: &str) -> Option<InstallState> {
    let line = s.lines().next()?;
    let (phase, detail) = line.split_once('\t').unwrap_or((line, ""));
    let detail = detail.to_string();
    match phase {
        "running" => Some(InstallState::Running(detail)),
        "done" => Some(InstallState::Done(detail)),
        "failed" => Some(InstallState::Failed(detail)),
        _ => None,
    }
}

pub fn read_state() -> Option<InstallState> {
    parse_state(&std::fs::read_to_string(STATE).ok()?)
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

/// Compare "0.4.0-dev" style versions: numbers part by part; a version with
/// a suffix ("-dev", "-rc1") comes before the same numbers without one.
pub fn newer(candidate: &str, current: &str) -> bool {
    fn split(v: &str) -> (Vec<u64>, bool) {
        let (nums, suffix) = v.split_once('-').map_or((v, false), |(n, _)| (n, true));
        (
            nums.split('.').map(|x| x.parse().unwrap_or(0)).collect(),
            suffix,
        )
    }
    let (a, a_pre) = split(candidate);
    let (b, b_pre) = split(current);
    let n = a.len().max(b.len());
    for i in 0..n {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    !a_pre && b_pre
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

/// Fetch `url` and `url.sig` into `dir`, verify the signature with
/// `keyring` and parse the manifest. Runs `curl` and `gpgv`.
pub fn fetch_verified(
    r: &mut dyn Runner,
    url: &str,
    keyring: &str,
    dir: &Path,
) -> Result<Manifest, String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let (man, sig) = (dir.join("manifest.json"), dir.join("manifest.json.sig"));
    for (u, p) in [(url.to_string(), &man), (format!("{url}.sig"), &sig)] {
        let out = r
            .run(
                &Cmd::new("curl")
                    .args(["-fsSL", "--max-filesize", "1048576", "-o"])
                    .arg(p.to_string_lossy().to_string())
                    .arg(u)
                    .timeout(Duration::from_secs(30)),
            )
            .map_err(|e| e.to_string())?;
        if !out.success() {
            return Err("Can't reach the update server".into());
        }
    }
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
        return Err("The update is not signed by CatosTV. Ignored".into());
    }
    let text = std::fs::read_to_string(&man).map_err(|e| e.to_string())?;
    let m = parse_manifest(&text).ok_or("The update information is damaged")?;
    let _ = std::fs::remove_dir_all(dir);
    Ok(m)
}

/// Fetch the manifest and its signature, verify, compare with the running
/// version. Runs `curl` and `gpgv`; call from a worker thread.
pub fn check(r: &mut dyn Runner) -> Result<Check, String> {
    let conf = std::fs::read_to_string(CONFIG).unwrap_or_default();
    let Some(url) = parse_config(&conf) else {
        return Ok(Check::NotSetUp);
    };
    if !Path::new(KEYRING).exists() {
        return Ok(Check::NotSetUp);
    }
    let dir = crate::env::runtime_dir().join("catostv-update-check");
    let m = fetch_verified(r, &url, KEYRING, &dir)?;
    Ok(compare(m, &parse_edition(&conf)))
}

/// For the installer, which goes by a release of its own edition only: the
/// day of another one's packages isn't what this edition was tested with.
fn of_edition(m: Manifest, edition: &str) -> Result<Manifest, String> {
    if m.edition == edition {
        Ok(m)
    } else {
        Err("no release of this edition".into())
    }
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

/// Start the install unit (polkit lets the TV account start exactly it).
pub fn install_cmd() -> Cmd {
    Cmd::new("systemctl").args(["--no-ask-password", "start", "--no-block", INSTALL_UNIT])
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
        assert!(newer("0.5.0", "0.4.0-dev"));
        assert!(newer("0.4.0", "0.4.0-dev"));
        assert!(!newer("0.4.0-dev", "0.4.0"));
        assert!(!newer("0.4.0", "0.4.0"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.3.9", "0.4.0-dev"));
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
            parse_state("running\tUpdating system packages\n"),
            Some(InstallState::Running("Updating system packages".into()))
        );
        assert_eq!(
            parse_state("done\t0.5.0"),
            Some(InstallState::Done("0.5.0".into()))
        );
        assert_eq!(parse_state("weird"), None);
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
            assert_eq!(of_edition(m, "wii").is_ok(), edition == "wii");
        }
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

    /// The root script that installs updates, with everything it would touch
    /// replaced: what it says about a release for a TV with this
    /// `updates.conf`.
    fn updater_says(conf: &str, manifest: &str) -> String {
        const DRIVER: &str = r#"
import importlib.machinery, importlib.util, sys, types
script, folder, manifest = sys.argv[1:]
loader = importlib.machinery.SourceFileLoader("update", script)
u = importlib.util.module_from_spec(importlib.util.spec_from_loader("update", loader))
loader.exec_module(u)
u.CONFIG, u.KEYRING, u.STATE, u.WORK = (f"{folder}/{n}" for n in ("conf", "conf", "state", "work"))
def fetch(url, path, limit):
    if path.endswith(".zst"):
        sys.exit("downloads the release")
    open(path, "w").write(manifest)
u.fetch = fetch
answer = types.SimpleNamespace(returncode=0, stdout="catostv 0.1\n")
u.subprocess = types.SimpleNamespace(run=lambda *a, **k: answer)
u.main()
"#;
        let dir = crate::testutil::TempDir::new("updater");
        std::fs::write(dir.path().join("conf"), conf).unwrap();
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target-root/usr/local/lib/catostv/update"
        );
        let out = std::process::Command::new("python3")
            .args(["-I", "-B", "-c", DRIVER, script])
            .arg(dir.path())
            .arg(manifest)
            .output()
            .expect("python3");
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    #[test]
    fn the_updater_keeps_to_this_edition_too() {
        let theirs = "url = https://u.example/m.json\n";
        let ours = "url = https://u.example/m.json\nedition = wii\n";
        let named = GOOD.replacen('{', r#"{"edition": "wii", "#, 1);
        let installs = |conf, manifest: &str| {
            let said = updater_says(conf, manifest);
            assert_ne!(
                said.contains("downloads the release"),
                said.contains("failed: This release is for another edition of CatosTV"),
                "{said}"
            );
            said.contains("downloads the release")
        };
        assert!(installs(theirs, GOOD) && installs(ours, &named));
        assert!(!installs(ours, GOOD) && !installs(theirs, &named));
    }

    #[test]
    fn a_fix_release_takes_a_fourth_number() {
        // TVs read "-suffix" as a pre-release: 1.0.3-2 is older than 1.0.3.
        assert!(newer("1.0.3.1", "1.0.3"));
        assert!(!newer("1.0.3-2", "1.0.3"));
        assert!(newer("1.0.4", "1.0.3.1"));
    }
}
