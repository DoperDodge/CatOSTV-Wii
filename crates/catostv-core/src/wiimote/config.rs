//! `~/.config/catostv/wiimote.conf`: pointer settings, button profiles and
//! which app uses which profile.
//!
//! ```text
//! version = 1
//! profile = standard
//! off-after = 15
//!
//! [pointer]
//! sensitivity = 50
//! bar = below
//!
//! [profile user-1]
//! name = Sofa
//! base = tv
//! bind a = select
//! bind hold:home = quick
//!
//! [app org.mozilla.firefox]
//! profile = pointer
//! ```
//!
//! Like `ui.conf` it can be edited by hand and can never stop anything from
//! starting: unknown and damaged lines are skipped, numbers are brought into
//! range, and a value that makes no sense is its default. The shipped
//! profiles are only written when the user changed them, so an update can
//! still improve the others.

use super::action::{Action, valid_app};
use super::bindings::{Binding, Trigger};
use super::profile::{Builtin, Hand, Profile, StickUse, builtins};
use crate::error::Result;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Format of the file. A step to a new version goes into [`migrate`].
pub const VERSION: u32 = 1;

/// Profiles the user can add.
pub const MAX_USER_PROFILES: usize = 12;
/// Letters of a profile name.
pub const MAX_NAME: usize = 24;

/// Minutes without use after which a remote is switched off, as Settings
/// offers them (0 = never).
pub const OFF_AFTER: [u16; 6] = [5, 10, 15, 30, 60, 0];

/// Where the sensor bar is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Bar {
    Above,
    #[default]
    Below,
}

impl Bar {
    pub fn name(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::Below => "below",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Above => "Above the screen",
            Self::Below => "Below the screen",
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::Above => Self::Below,
            Self::Below => Self::Above,
        }
    }
}

/// When the system pointer (the one apps show) is the Wii hand.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum HandLook {
    /// While a Wii Remote is connected.
    #[default]
    WithRemote,
    Always,
    Never,
}

impl HandLook {
    pub const ALL: [HandLook; 3] = [Self::WithRemote, Self::Always, Self::Never];

    pub fn name(self) -> &'static str {
        match self {
            Self::WithRemote => "with-remote",
            Self::Always => "always",
            Self::Never => "never",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::WithRemote => "With a Wii Remote",
            Self::Always => "Always",
            Self::Never => "Never",
        }
    }

    pub fn cycle(self, delta: i32) -> Self {
        let n = Self::ALL.len() as i32;
        let i = Self::ALL.iter().position(|h| *h == self).unwrap_or(0) as i32;
        Self::ALL[(i + delta).rem_euclid(n) as usize]
    }
}

/// The part of the remote's view that is the screen, from calibration: where
/// the remote aims (see `pointer::Aim`) at its corners, clockwise from the
/// top left. Seen from a seat to the side it leans.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub corners: [(f64, f64); 4],
}

impl Bounds {
    /// Smallest and largest share of the camera's width a side can take.
    const SIZE: std::ops::RangeInclusive<f64> = 0.06..=1.4;
    /// How far a side can lean: twice what a seat 35° to the side makes.
    const LEAN: f64 = 0.7;

    /// `None` when no screen looks like this (a corner was skipped, two
    /// presses hit the same spot, left and right are swapped).
    pub fn new(corners: [(f64, f64); 4]) -> Option<Self> {
        // As exact as the file: what is saved is what is used.
        let round = |v: f64| (v * 1e4).round() / 1e4;
        let corners = corners.map(|(x, y)| (round(x), round(y)));
        // Two opposite sides, each as (how far along, how far across).
        let sides = |a: (f64, f64), b: (f64, f64)| {
            [a, b].iter().all(|(along, across)| {
                Self::SIZE.contains(along) && across.abs() <= Self::LEAN * along
            }) && a.0 <= 2.0 * b.0
                && b.0 <= 2.0 * a.0
        };
        let [tl, tr, br, bl] = corners;
        let ok = corners.iter().all(|(x, y)| x.abs() < 3.0 && y.abs() < 3.0)
            && sides((tr.0 - tl.0, tr.1 - tl.1), (br.0 - bl.0, br.1 - bl.1))
            && sides((bl.1 - tl.1, bl.0 - tl.0), (br.1 - tr.1, br.0 - tr.0));
        ok.then_some(Self { corners })
    }

    /// An upright one, as it is.
    pub const fn upright(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        Self {
            corners: [(left, top), (right, top), (right, bottom), (left, bottom)],
        }
    }

    fn encode(&self) -> String {
        self.corners
            .map(|(x, y)| format!("{x:.4},{y:.4}"))
            .join(" ")
    }

    fn parse(s: &str) -> Option<Self> {
        let v: Vec<(f64, f64)> = s
            .split_whitespace()
            .map(|p| {
                let (x, y) = p.split_once(',')?;
                Some((x.parse().ok()?, y.parse().ok()?))
            })
            .collect::<Option<_>>()?;
        Self::new(v.try_into().ok()?)
    }
}

/// Settings → Bluetooth → Wii Remote → Pointer. Amounts are 0 to 100.
#[derive(Debug, Clone, PartialEq)]
pub struct PointerSettings {
    pub enabled: bool,
    /// 50 = the remote's own movement; each 50 halves or doubles it.
    pub sensitivity: u8,
    pub smoothing: u8,
    /// How much shaking is ignored while the hand is held still.
    pub jitter: u8,
    /// Sticks and tilting: how far before anything moves.
    pub dead_zone: u8,
    /// Sticks and motion: how much faster far pushes and quick turns are.
    pub acceleration: u8,
    pub bar: Bar,
    /// Output name; empty = the one CatosTV is on.
    pub display: String,
    pub bounds: Option<Bounds>,
    pub invert_x: bool,
    pub invert_y: bool,
    /// Point by turning or tilting the remote when it sees no sensor bar.
    pub motion: bool,
    /// A short buzz when the hand reaches something that can be pressed.
    pub feedback: bool,
    pub look: HandLook,
}

impl Default for PointerSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            sensitivity: 50,
            smoothing: 40,
            jitter: 30,
            dead_zone: 30,
            acceleration: 30,
            bar: Bar::default(),
            display: String::new(),
            bounds: None,
            invert_x: false,
            invert_y: false,
            motion: false,
            feedback: true,
            look: HandLook::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub pointer: PointerSettings,
    /// Minutes without use after which the remote is switched off, as a Wii
    /// does it; otherwise it runs until its batteries are empty. 0 = never.
    pub off_after: u16,
    /// The profile used everywhere without its own choice.
    pub profile: String,
    /// The shipped profiles first, then the user's.
    pub profiles: Vec<Profile>,
    /// App (its id on Home) → profile.
    pub apps: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pointer: PointerSettings::default(),
            off_after: 15,
            profile: Builtin::Standard.id().into(),
            profiles: builtins(),
            apps: BTreeMap::new(),
        }
    }
}

fn on_off(v: bool) -> &'static str {
    if v { "on" } else { "off" }
}

fn parse_bool(s: &str) -> Option<bool> {
    match s {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

/// 0..=100, whatever was written.
fn parse_amount(s: &str) -> Option<u8> {
    let v: f64 = s.parse().ok()?;
    v.is_finite().then(|| v.clamp(0.0, 100.0).round() as u8)
}

/// A name as it may be stored and shown: one line, not empty, not endless.
pub fn clean_name(s: &str) -> Option<String> {
    let one_line: String = s.chars().filter(|c| !c.is_control()).collect();
    let name: String = one_line.trim().chars().take(MAX_NAME).collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// `[section]` and its `key = value` lines, comments and blanks left out.
type Section = (String, Vec<(String, String)>);

/// A heading that can't be read, or that ran into the line before it. What
/// follows is nobody's then: as lines of the section before, it would give a
/// profile the buttons of another one.
fn lost_heading(line: &str) -> bool {
    let without_bracket = line.ends_with(']') && !line.contains('[');
    let key = line.split_once('=').map(|(k, _)| k.trim());
    match line.chars().next() {
        Some('[') => true,
        Some('#') => without_bracket || line[1..].trim_start().starts_with('['),
        // A profile may be called anything.
        _ if key == Some("name") => false,
        _ => {
            without_bracket
                || ["[pointer]", "[profile ", "[app "]
                    .iter()
                    .any(|h| line.contains(h))
        }
    }
}

fn sections(text: &str) -> Vec<Section> {
    let mut out: Vec<Section> = vec![(String::new(), Vec::new())];
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push((name.trim().to_string(), Vec::new()));
        } else if lost_heading(line) {
            out.push(("?".into(), Vec::new()));
        } else if line.starts_with('#') {
            continue;
        } else if let (Some((k, v)), Some(last)) = (line.split_once('='), out.last_mut()) {
            last.1.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

/// The file, with a mark in place of what isn't text: it costs the line it is
/// in, not all of them.
fn read(path: &Path) -> std::io::Result<String> {
    Ok(String::from_utf8_lossy(&std::fs::read(path)?).into_owned())
}

fn version_of(sections: &[Section]) -> u32 {
    sections
        .first()
        .and_then(|(_, kv)| kv.iter().find(|(k, _)| k == "version"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0)
}

/// Bring a file of an older version up to [`VERSION`], one step per version
/// (raising `VERSION` without writing the step does not compile). A newer
/// file is read as far as it is understood.
fn migrate(from: u32, sections: Vec<Section>) -> Vec<Section> {
    const STEPS: [fn(Vec<Section>) -> Vec<Section>; VERSION as usize] = [
        // 0 → 1: no `version` line, written by hand with version 1's keys.
        |s| s,
    ];
    STEPS
        .iter()
        .skip(from as usize)
        .fold(sections, |s, step| step(s))
}

impl Config {
    /// `~/.config/catostv/wiimote.conf`
    pub fn path() -> PathBuf {
        crate::prefs::path().with_file_name("wiimote.conf")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> Self {
        read(path).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path())
    }

    /// Replace the file in one step. One written by a newer CatosTV is kept
    /// beside it first: it may hold settings this version does not know.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if let Ok(old) = read(path) {
            let version = version_of(&sections(&old));
            if version > VERSION {
                let keep = path.with_extension(format!("conf.v{version}"));
                if !keep.exists() {
                    crate::key_mapper::write_atomic(&keep, &old, 0o644)?;
                }
            }
        }
        crate::key_mapper::write_atomic(path, &self.to_text(), 0o644)
    }

    pub fn parse(text: &str) -> Self {
        let all = sections(text);
        let version = version_of(&all);
        let all = migrate(version, all);
        let mut c = Self::default();
        let mut active = None;
        for (name, kv) in &all {
            match name.split_once(' ') {
                None if name.is_empty() => {
                    let value = |key: &str| kv.iter().find(|(k, _)| k == key).map(|(_, v)| v);
                    active = value("profile").cloned();
                    if let Some(m) = value("off-after").and_then(|v| v.parse::<u16>().ok()) {
                        c.off_after = m.min(600);
                    }
                }
                None if name == "pointer" => c.pointer = parse_pointer(kv),
                Some(("profile", id)) => {
                    if let Some(p) = parse_profile(id.trim(), kv) {
                        match c.profiles.iter().position(|x| x.id == p.id) {
                            Some(i) => c.profiles[i] = p,
                            None if c.user_profiles() < MAX_USER_PROFILES => c.profiles.push(p),
                            None => {}
                        }
                    }
                }
                Some(("app", app)) => {
                    let app = app.trim();
                    if let Some((_, id)) = kv.iter().find(|(k, _)| k == "profile")
                        && valid_app(app)
                    {
                        c.apps.insert(app.to_string(), id.clone());
                    }
                }
                _ => {}
            }
        }
        if let Some(id) = active.filter(|id| c.get(id).is_some()) {
            c.profile = id;
        }
        let known: Vec<String> = c.profiles.iter().map(|p| p.id.clone()).collect();
        c.apps.retain(|_, id| known.contains(id));
        c
    }

    pub fn to_text(&self) -> String {
        let p = &self.pointer;
        let mut t = format!(
            "# CatosTV: Wii Remote (Settings, Bluetooth, Wii Remote)\n\
             version = {VERSION}\n\
             profile = {}\n\
             off-after = {}\n\n\
             [pointer]\n\
             enabled = {}\n\
             sensitivity = {}\n\
             smoothing = {}\n\
             jitter = {}\n\
             dead-zone = {}\n\
             acceleration = {}\n\
             bar = {}\n\
             invert-x = {}\n\
             invert-y = {}\n\
             motion = {}\n\
             feedback = {}\n\
             look = {}\n",
            self.profile,
            self.off_after,
            on_off(p.enabled),
            p.sensitivity,
            p.smoothing,
            p.jitter,
            p.dead_zone,
            p.acceleration,
            p.bar.name(),
            on_off(p.invert_x),
            on_off(p.invert_y),
            on_off(p.motion),
            on_off(p.feedback),
            p.look.name(),
        );
        if !p.display.is_empty() {
            t += &format!("display = {}\n", p.display);
        }
        if let Some(b) = &p.bounds {
            t += &format!("screen = {}\n", b.encode());
        }
        for p in &self.profiles {
            if p.builtin().is_some() && !p.is_changed() {
                continue;
            }
            t += &format!("\n[profile {}]\n", p.id);
            if p.builtin().is_none() {
                t += &format!("name = {}\nbase = {}\n", p.name, p.base.id());
            }
            t += &format!(
                "hand = {}\nstick = {}\nsideways = {}\n",
                p.hand.name(),
                p.stick.name(),
                on_off(p.sideways)
            );
            for b in &p.bindings {
                t += &format!("bind {} = {}\n", b.trigger.encode(), b.action.encode());
            }
        }
        for (app, id) in &self.apps {
            t += &format!("\n[app {app}]\nprofile = {id}\n");
        }
        t
    }

    // ------------------------------------------------------- profiles

    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    /// The profile used without a choice of its own (there is always one).
    pub fn active(&self) -> &Profile {
        self.get(&self.profile).unwrap_or(&self.profiles[0])
    }

    /// The profile for the app in front (`None` = CatosTV itself).
    pub fn for_app(&self, app: Option<&str>) -> &Profile {
        app.and_then(|a| self.apps.get(a))
            .and_then(|id| self.get(id))
            .unwrap_or_else(|| self.active())
    }

    fn user_profiles(&self) -> usize {
        self.profiles
            .iter()
            .filter(|p| p.builtin().is_none())
            .count()
    }

    /// Copy a profile; the new one's id, or `None` when there are enough.
    pub fn duplicate(&mut self, id: &str, name: &str) -> Option<String> {
        if self.user_profiles() >= MAX_USER_PROFILES {
            return None;
        }
        let from = self.get(id)?.clone();
        let new = (1..)
            .map(|n| format!("user-{n}"))
            .find(|n| self.get(n).is_none())?;
        self.profiles.push(Profile {
            id: new.clone(),
            name: clean_name(name)?,
            ..from
        });
        Some(new)
    }

    /// Only the user's own profiles have a name of their own.
    pub fn rename(&mut self, id: &str, name: &str) -> bool {
        match (self.get_mut(id), clean_name(name)) {
            (Some(p), Some(name)) if p.builtin().is_none() => {
                p.name = name;
                true
            }
            _ => false,
        }
    }

    /// Delete one of the user's profiles. Whatever used it goes back to the
    /// default.
    pub fn delete(&mut self, id: &str) -> bool {
        if Builtin::from_id(id).is_some() || self.get(id).is_none() {
            return false;
        }
        self.profiles.retain(|p| p.id != id);
        self.apps.retain(|_, p| p != id);
        if self.profile == id {
            self.profile = Builtin::Standard.id().into();
        }
        true
    }

    /// The profile after `id` in the list ("Next button profile"). "Hands
    /// off" is left out: nothing on the remote could leave it again.
    pub fn next_after(&self, id: &str) -> &str {
        let ids: Vec<&str> = self
            .profiles
            .iter()
            .filter(|p| p.base != Builtin::HandsOff)
            .map(|p| p.id.as_str())
            .collect();
        let at = ids.iter().position(|i| *i == id);
        ids[at.map_or(0, |i| (i + 1) % ids.len())]
    }
}

fn parse_pointer(kv: &[(String, String)]) -> PointerSettings {
    let mut p = PointerSettings::default();
    for (k, v) in kv {
        let amount = |old: u8| parse_amount(v).unwrap_or(old);
        let flag = |old: bool| parse_bool(v).unwrap_or(old);
        match k.as_str() {
            "enabled" => p.enabled = flag(p.enabled),
            "sensitivity" => p.sensitivity = amount(p.sensitivity),
            "smoothing" => p.smoothing = amount(p.smoothing),
            "jitter" => p.jitter = amount(p.jitter),
            "dead-zone" => p.dead_zone = amount(p.dead_zone),
            "acceleration" => p.acceleration = amount(p.acceleration),
            "bar" => match v.as_str() {
                "above" => p.bar = Bar::Above,
                "below" => p.bar = Bar::Below,
                _ => {}
            },
            // Output names go into nothing but a comparison; still one word.
            "display" if v.len() <= 64 && !v.contains(char::is_whitespace) => {
                p.display.clone_from(v);
            }
            "screen" => p.bounds = Bounds::parse(v),
            "invert-x" => p.invert_x = flag(p.invert_x),
            "invert-y" => p.invert_y = flag(p.invert_y),
            "motion" => p.motion = flag(p.motion),
            "feedback" => p.feedback = flag(p.feedback),
            "look" => {
                if let Some(l) = HandLook::ALL.into_iter().find(|l| l.name() == v) {
                    p.look = l;
                }
            }
            _ => {}
        }
    }
    p
}

fn parse_profile(id: &str, kv: &[(String, String)]) -> Option<Profile> {
    let value = |key: &str| kv.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let builtin = Builtin::from_id(id);
    let user = id
        .strip_prefix("user-")
        .is_some_and(|n| n.len() <= 4 && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if builtin.is_none() && !user {
        return None;
    }
    let base = builtin
        .or_else(|| Builtin::from_id(value("base")?))
        .unwrap_or(Builtin::Standard);
    let factory = base.profile();
    let mut bindings: Vec<Binding> = Vec::new();
    for (k, v) in kv {
        if let Some(t) = k.strip_prefix("bind ").and_then(Trigger::parse)
            && let Some(action) = Action::parse(v)
            && !bindings.iter().any(|b| b.trigger == t)
        {
            bindings.push(Binding { trigger: t, action });
        }
    }
    Some(Profile {
        id: id.into(),
        name: match builtin {
            Some(b) => b.label().into(),
            None => value("name")
                .and_then(clean_name)
                .unwrap_or_else(|| id.to_string()),
        },
        base,
        hand: value("hand").and_then(Hand::parse).unwrap_or(factory.hand),
        stick: value("stick")
            .and_then(StickUse::parse)
            .unwrap_or(factory.stick),
        sideways: value("sideways")
            .and_then(parse_bool)
            .unwrap_or(factory.sideways),
        bindings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiimote::button::Button::{A, B, Home, One};

    fn custom() -> Config {
        let pointer = PointerSettings {
            enabled: false,
            sensitivity: 75,
            smoothing: 10,
            jitter: 0,
            dead_zone: 55,
            acceleration: 100,
            bar: Bar::Above,
            display: "HDMI-A-1".into(),
            bounds: Bounds::new([(0.2, 0.31), (0.79, 0.28), (0.78, 0.64), (0.25, 0.61)]),
            invert_x: true,
            invert_y: true,
            motion: true,
            feedback: false,
            look: HandLook::Never,
        };
        let mut c = Config {
            pointer,
            off_after: 0,
            ..Config::default()
        };
        let id = c.duplicate("tv", "  Sofa = nap [1] ").unwrap();
        let p = c.get_mut(&id).unwrap();
        p.assign(
            Trigger::press(&[A, B]),
            Action::Launch("a b=c".into()),
            true,
        );
        p.assign(Trigger::hold(&[One]), Action::Key(57), true);
        p.stick = StickUse::Off;
        c.get_mut("standard")
            .unwrap()
            .assign(Trigger::press(&[One]), Action::Mute, true);
        c.profile = id;
        c.apps
            .insert("org.mozilla.firefox".into(), "pointer".into());
        c
    }

    #[test]
    fn everything_survives_a_round_trip() {
        let c = custom();
        assert_eq!(Config::parse(&c.to_text()), c);
        let d = Config::default();
        assert_eq!(Config::parse(&d.to_text()), d);
        assert_eq!(Config::parse(""), d);
        // Untouched profiles are not frozen into the file.
        assert!(!d.to_text().contains("[profile"));
        assert!(c.to_text().contains("[profile standard]"));
        assert!(!c.to_text().contains("[profile tv]"));
    }

    #[test]
    fn numbers_are_brought_into_range_and_nonsense_is_the_default() {
        let c = Config::parse(
            "version = 1\nprofile = gone\noff-after = soon\n[pointer]\nsensitivity = 900\nsmoothing = -5\n\
             jitter = lots\ndead-zone = NaN\nbar = sideways\nenabled = maybe\n\
             screen = 0.5,0.5,0.4,0.6\nlook = green\ndisplay = two words\nnew-thing = 3\n",
        );
        let d = PointerSettings::default();
        assert_eq!(c.pointer.sensitivity, 100);
        assert_eq!(c.pointer.smoothing, 0);
        assert_eq!(c.pointer.jitter, d.jitter);
        assert_eq!(c.pointer.dead_zone, d.dead_zone);
        assert_eq!(c.pointer.bar, d.bar);
        assert_eq!(c.pointer.bounds, None);
        assert_eq!(c.pointer.look, d.look);
        assert_eq!(c.pointer.display, "");
        assert!(c.pointer.enabled);
        assert_eq!(c.profile, "standard");
        assert_eq!(c.off_after, 15);
        assert!(OFF_AFTER.contains(&c.off_after));
        assert_eq!(Config::parse("off-after = 60000").off_after, 600);
    }

    #[test]
    fn a_damaged_file_keeps_what_can_be_read() {
        let good = custom().to_text();
        // Cut anywhere, and with every line damaged in turn: never a panic,
        // always a way Home, always a usable profile.
        for cut in 0..good.len() {
            if good.is_char_boundary(cut) {
                let c = Config::parse(&good[..cut]);
                assert!(c.get(&c.profile).is_some());
                assert!(c.profiles.len() >= Builtin::ALL.len());
            }
        }
        let c = Config::parse(&good.replace("bind hold:one", "bind hold:").replace(
            "bind a+b = app:a b=c",
            "bind a+b+b+q = app:a b=c\nbind = \n= x\n[\n]\n[profile]\n[profile ../x]\nbind a = home",
        ));
        let sofa = c.get("user-1").unwrap();
        assert_eq!(sofa.name, "Sofa = nap [1]");
        assert_eq!(sofa.action_of(Trigger::press(&[A, B])), None);
        assert_eq!(
            sofa.action_of(Trigger::press(&[Home])),
            Some(&Action::Home),
            "the readable bindings are kept"
        );
        assert_eq!(c.profiles.len(), 6, "an id with a path in it is refused");
    }

    #[test]
    fn a_profile_may_be_called_anything() {
        for name in [
            "Kids]",
            "[pointer]",
            "TV [app x]",
            "a [profile b",
            "# 1",
            "?",
        ] {
            let mut c = custom();
            let id = c.duplicate("game", name).unwrap();
            assert_eq!(c.get(&id).unwrap().name, name);
            assert_eq!(Config::parse(&c.to_text()), c, "{name}");
        }
        for heading in ["[pointer]", "[profile tv]", "[app vlc]"] {
            assert!(!lost_heading(&format!("name = {heading}")));
            assert!(lost_heading(&format!("sensitivity = 5{heading}")));
        }
    }

    #[test]
    fn one_wrong_byte_costs_one_line() {
        let dir = crate::testutil::TempDir::new("wiimote-conf3");
        let path = dir.path().join("wiimote.conf");
        let mut good = custom();
        let mine = good.duplicate("game", "Mine").unwrap();
        good.apps.insert("vlc".into(), mine.clone());
        let text = good.to_text().into_bytes();
        // Settings, buttons and profiles that aren't as they were.
        let wrong = |c: &Config| {
            let pointer = usize::from(c.pointer != good.pointer);
            let gone = good.profiles.iter().filter(|p| c.get(&p.id).is_none());
            let changed = c.profiles.iter().filter_map(|p| {
                let was = good.get(&p.id)?;
                let new = p.bindings.iter().filter(|b| !was.bindings.contains(b));
                let lost = was.bindings.iter().filter(|b| !p.bindings.contains(b));
                let rest = (p.hand, p.stick, p.sideways) != (was.hand, was.stick, was.sideways);
                Some((new.count(), lost.count(), rest))
            });
            let (new, lost) = changed.fold((0, 0), |(n, l), c| (n.max(c.0), l + c.1));
            (pointer, gone.count(), new, lost)
        };
        assert_eq!(wrong(&Config::parse(&good.to_text())), (0, 0, 0, 0));
        // Every place in and around the headings, and some of the others.
        let headings: Vec<usize> = (good.to_text().match_indices("\n["))
            .flat_map(|(at, _)| at - 1..at + 22)
            .filter(|at| *at < text.len())
            .collect();
        let others = (0..text.len()).step_by(5);
        for at in headings.into_iter().chain(others) {
            for byte in [b'X', b'=', b'[', b']', b'#', b'\n', 0xff] {
                let mut bad = text.clone();
                bad[at] = byte;
                let c = Config::parse(&String::from_utf8_lossy(&bad));
                let line = String::from_utf8_lossy(&bad[at.saturating_sub(20)..]);
                let line: String = line.chars().take(40).collect();
                let (_, gone, new, _) = wrong(&c);
                assert!(gone <= 1, "{gone} profiles are gone: {line:?}");
                // Never another profile's buttons, nor another app's profile.
                assert!(new <= 1, "{new} buttons do something else: {line:?}");
                for (app, profile) in &good.apps {
                    let now = c.apps.get(app).unwrap_or(profile);
                    assert_eq!(now, profile, "{app}: {line:?}");
                }
            }
        }
        // Not text in one place: the rest is read, and kept by the next save.
        let mut bad = text.clone();
        let at = good.to_text().find("jitter").unwrap();
        bad[at] = 0xff;
        std::fs::write(&path, &bad).unwrap();
        let mut c = Config::load_from(&path);
        c.pointer.jitter = good.pointer.jitter;
        assert_eq!(c, good);
        // The profile whose name can't be read is the only one that is lost.
        let bad = good
            .to_text()
            .replace(&format!("[profile {mine}]"), "[profile ");
        let c = Config::parse(&bad);
        assert_eq!(c.get(&mine), None);
        assert_eq!(wrong(&c), (0, 1, 0, 0));
        good.apps.remove("vlc");
        assert_eq!(c.apps, good.apps);
    }

    #[test]
    fn a_file_without_a_version_is_read_as_version_1() {
        let c = Config::parse("[pointer]\nsensitivity = 70\nenabled = no\n");
        assert_eq!(c.pointer.sensitivity, 70);
        assert!(!c.pointer.enabled);
        assert!(c.to_text().contains("version = 1\n"));
    }

    #[test]
    fn a_newer_file_is_read_and_kept_aside() {
        let dir = crate::testutil::TempDir::new("wiimote-conf");
        let path = dir.path().join("wiimote.conf");
        let newer = custom()
            .to_text()
            .replace("version = 1", "version = 7\nhologram = on");
        std::fs::write(&path, &newer).unwrap();
        let mut c = Config::load_from(&path);
        assert_eq!(c.pointer.sensitivity, 75);
        assert_eq!(c.active().name, "Sofa = nap [1]");
        c.pointer.sensitivity = 20;
        c.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path).pointer.sensitivity, 20);
        let kept = std::fs::read_to_string(dir.path().join("wiimote.conf.v7")).unwrap();
        assert_eq!(kept, newer);
        // The copy is the original; later saves leave it alone.
        c.save_to(&path).unwrap();
        let kept = dir.path().join("wiimote.conf.v7");
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), newer);
        // A wrong byte in it changes nothing about that.
        std::fs::remove_file(&kept).unwrap();
        std::fs::write(&path, [newer.as_bytes(), &[0xff]].concat()).unwrap();
        c.save_to(&path).unwrap();
        assert!(std::fs::read_to_string(&kept).unwrap().starts_with(&newer));
    }

    #[test]
    fn it_persists_and_a_missing_file_is_the_default() {
        let dir = crate::testutil::TempDir::new("wiimote-conf2");
        let path = dir.path().join("deep/wiimote.conf");
        assert_eq!(Config::load_from(&path), Config::default());
        custom().save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path), custom());
    }

    #[test]
    fn user_profiles() {
        let mut c = Config::default();
        assert!(!c.delete("standard"));
        assert!(!c.rename("standard", "Mine"));
        let a = c.duplicate("standard", "One").unwrap();
        let b = c.duplicate(&a, "Two").unwrap();
        assert_ne!(a, b);
        c.profile.clone_from(&a);
        c.apps.insert("steam".into(), a.clone());
        assert!(c.rename(&a, "  A name that is much longer than it may be  "));
        assert_eq!(c.get(&a).unwrap().name.chars().count(), MAX_NAME);
        assert!(!c.rename(&a, " \n "));
        assert!(c.delete(&a));
        assert_eq!(c.profile, "standard");
        assert!(c.apps.is_empty());
        // The freed id is used again; there is an end to it.
        while c.duplicate("tv", "x").is_some() {}
        assert_eq!(c.user_profiles(), MAX_USER_PROFILES);
        assert_eq!(c.duplicate("nope", "x"), None);
    }

    #[test]
    fn apps_can_have_their_own_profile() {
        let mut c = Config::default();
        c.apps.insert("steam".into(), "game".into());
        assert_eq!(c.for_app(Some("steam")).id, "game");
        assert_eq!(c.for_app(Some("other")).id, "standard");
        assert_eq!(c.for_app(None).id, "standard");
        // A profile that no longer exists falls back to the default.
        let c = Config::parse("[app steam]\nprofile = user-9\n");
        assert_eq!(c.for_app(Some("steam")).id, "standard");
    }

    #[test]
    fn next_profile_never_lands_on_hands_off() {
        let c = custom();
        let mut id = "standard".to_string();
        let mut seen = vec![];
        for _ in 0..5 {
            id = c.next_after(&id).to_string();
            seen.push(id.clone());
        }
        assert_eq!(seen, ["tv", "pointer", "game", "user-1", "standard"]);
        assert_eq!(c.next_after("hands-off"), "standard");
    }

    #[test]
    fn bounds_must_look_like_a_screen() {
        let new = |l, t, r, b| Bounds::new(Bounds::upright(l, t, r, b).corners);
        assert!(new(0.2, 0.3, 0.8, 0.64).is_some());
        // Swapped, empty, or not numbers.
        assert_eq!(new(0.8, 0.3, 0.2, 0.64), None);
        assert_eq!(new(0.5, 0.5, 0.5, 0.5), None);
        assert_eq!(new(f64::NAN, 0.3, 0.8, 0.6), None);
        assert_eq!(new(0.2, f64::NEG_INFINITY, 0.8, 0.6), None);
        // One corner that was taken somewhere else entirely.
        for corner in 0..4 {
            for off in [(0.5, 0.0), (-0.5, 0.0), (0.0, 0.5), (0.0, -0.5)] {
                let mut c = Bounds::upright(-0.28, -0.35, 0.28, -0.03).corners;
                c[corner].0 += off.0;
                c[corner].1 += off.1;
                assert_eq!(Bounds::new(c), None, "corner {corner} off by {off:?}");
            }
        }
        for bad in [
            "1,2,3",
            "",
            "0.5,0.5,0.4,0.6",
            "0,0 1,0 1,1",
            "0,0 1,0 1,1 0,x",
        ] {
            assert_eq!(Bounds::parse(bad), None, "{bad}");
        }
        let b = new(-0.28, -0.35, 0.28, -0.03).unwrap();
        assert_eq!(Bounds::parse(&b.encode()), Some(b));
    }
}
