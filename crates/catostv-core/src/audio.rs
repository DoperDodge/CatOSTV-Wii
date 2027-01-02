//! PipeWire / WirePlumber adapter (`wpctl`, plus `pactl` for card profiles).
//!
//! * Volume/mute of the default sink: `wpctl get-volume` / `set-volume` /
//!   `set-mute` on `@DEFAULT_AUDIO_SINK@`.
//! * Output devices: the `Audio → Sinks:` section of `wpctl status`
//!   (WirePlumber 0.5), see [`parse_wpctl_sinks`].
//! * HDMI card profiles: `pactl list cards` / `pactl set-card-profile`
//!   (pipewire-pulse; `pactl` is in Arch `libpulse`, a hard dependency of
//!   `pipewire-pulse`), see [`hdmi_profile_hint`].
//!
//! Text parsers assume the English UI strings of `wpctl`/`pactl`; the
//! installed system's locale is `en_US.UTF-8` (`install::LOCALE`).

use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::process::{Cmd, Runner};

const SINK: &str = "@DEFAULT_AUDIO_SINK@";

/// Volume change per key press, in percentage points.
pub const VOLUME_STEP: i8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VolumeState {
    /// 0–100 (CatosTV never boosts above 100 %).
    pub percent: u8,
    pub muted: bool,
}

/// Parse `wpctl get-volume` output: `Volume: 0.45` or `Volume: 0.45 [MUTED]`.
pub fn parse_volume(text: &str) -> Option<VolumeState> {
    let rest = text.trim().strip_prefix("Volume:")?.trim();
    let number = rest.split_whitespace().next()?;
    let value: f32 = number.parse().ok()?;
    Some(VolumeState {
        percent: (value * 100.0).round().clamp(0.0, 100.0) as u8,
        muted: rest.contains("[MUTED]"),
    })
}

pub fn get(r: &mut dyn Runner) -> Result<VolumeState> {
    let out = r.run_ok(&Cmd::new("wpctl").args(["get-volume", SINK]))?;
    parse_volume(&out.stdout).ok_or_else(|| Error::msg("could not read the volume"))
}

/// Change volume by `delta` percentage points (clamped to 0–100) and return
/// the new state as reported by PipeWire. Turning it up also unmutes.
pub fn step(r: &mut dyn Runner, delta: i8) -> Result<VolumeState> {
    let arg = if delta >= 0 {
        format!("{delta}%+")
    } else {
        format!("{}%-", -(delta as i16))
    };
    r.run_ok(&Cmd::new("wpctl").args(["set-volume", "-l", "1.0", SINK, &arg]))?;
    if delta > 0 {
        r.run_ok(&Cmd::new("wpctl").args(["set-mute", SINK, "0"]))?;
    }
    get(r)
}

/// At maximum HDMI volume, another Up press turns up the TV itself.
/// Read the current output here so native players and the shell's fallback
/// use the same handoff, even while the shell's snapshots are paused.
pub fn step_with_tv(
    r: &mut dyn Runner,
    delta: i8,
    cec_device: Option<&str>,
) -> Result<VolumeState> {
    if delta > 0
        && let Some(device) = cec_device
    {
        let v = get(r)?;
        if v.percent >= 100
            && !v.muted
            && sinks(r)?
                .iter()
                .any(|s| s.is_default && s.kind == SinkKind::Hdmi)
        {
            r.run_ok(&crate::cec::tv_volume_cmd(device, true))?;
            return Ok(v);
        }
    }
    step(r, delta)
}

/// Set the volume to `percent` (0–100), unmuting too when `unmute`.
pub fn set(r: &mut dyn Runner, percent: u8, unmute: bool) -> Result<VolumeState> {
    let level = format!("{:.2}", f32::from(percent.min(100)) / 100.0);
    r.run_ok(&Cmd::new("wpctl").args(["set-volume", SINK, &level]))?;
    if unmute {
        r.run_ok(&Cmd::new("wpctl").args(["set-mute", SINK, "0"]))?;
    }
    get(r)
}

/// Mute was pressed: the sound goes off, or comes back. What it is now is
/// read first, and what it should be is then said as *on* or *off*, so a
/// command that is repeated on the way does not turn it round.
pub fn mute_pressed(r: &mut dyn Runner) -> Result<VolumeState> {
    let to = if get(r)?.muted { "0" } else { "1" };
    r.run_ok(&Cmd::new("wpctl").args(["set-mute", SINK, to]))?;
    get(r)
}

/// Two presses of Mute this close together are one press that came in by
/// two ways. Nobody presses twice on purpose that quickly.
const SAME_PRESS: Duration = Duration::from_millis(250);

/// The Mute key, wherever it is pressed: one press counts once.
#[derive(Debug, Default)]
pub struct MuteKey {
    last: Option<Instant>,
}

impl MuteKey {
    /// Mute came in at `now`: does it count?
    pub fn counts(&mut self, now: Instant) -> bool {
        let last = self.last.replace(now);
        last.is_none_or(|t| now.saturating_duration_since(t) >= SAME_PRESS)
    }
}

// ---------------------------------------------------------------------------
// Output devices (sinks)
// ---------------------------------------------------------------------------

/// What kind of output a sink is, for icons and the TV-sink heuristic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SinkKind {
    /// HDMI or DisplayPort audio (the TV or an AV receiver).
    Hdmi,
    /// Built-in speakers, line out, headphone jack.
    Analog,
    Bluetooth,
    Usb,
    Other,
}

impl SinkKind {
    pub fn label(self) -> &'static str {
        match self {
            SinkKind::Hdmi => "TV (HDMI)",
            SinkKind::Analog => "Speakers / headphones",
            SinkKind::Bluetooth => "Bluetooth",
            SinkKind::Usb => "USB audio",
            SinkKind::Other => "Audio output",
        }
    }
}

/// One audio output device as listed by `wpctl status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sink {
    /// PipeWire object id (changes across restarts; use for `set-default`).
    pub id: u32,
    /// Description shown by `wpctl status`, e.g. "Built-in Audio Digital Stereo (HDMI)".
    pub name: String,
    /// PipeWire `node.name` from `wpctl status --name`
    /// (e.g. `alsa_output.pci-0000_01_00.1.hdmi-stereo`), stable across
    /// reboots. `None` if that query failed.
    pub node_name: Option<String>,
    pub is_default: bool,
    pub kind: SinkKind,
    /// The output is not there yet: it appears when this card (the first
    /// name) is switched to this profile (the second). On most laptops the
    /// speakers and the TV share one card, and it has one of them at a time.
    pub through: Option<(String, String)>,
}

impl Sink {
    /// What it is called in every session, unlike its number.
    pub fn key(&self) -> &str {
        self.node_name.as_deref().unwrap_or(&self.name)
    }
}

/// One entry of the `Audio → Sinks:` section of `wpctl status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    pub id: u32,
    /// Description (or node name with `--name`), padding and `[vol: …]` removed.
    pub text: String,
    pub is_default: bool,
}

fn is_tree_char(c: char) -> bool {
    c.is_whitespace() || matches!(c, '│' | '├' | '└' | '─')
}

/// Parse the `Audio → Sinks:` section of `wpctl status` (WirePlumber 0.5).
///
/// Format (wpctl.c: tree prefix ` │  `, then `%c %4u. %-35s`, then an
/// optional ` [vol: %.2f]` / ` [vol: %.2f MUTED]`):
///
/// ```text
/// Audio
///  ├─ Sinks:
///  │      43. USB Audio Front Headphones          [vol: 1.00]
///  │  *  111. HDA NVidia Digital Stereo (HDMI 2)  [vol: 1.00]
///  │
///  ├─ Sources:
/// ```
///
/// The `Video` section also has a `Sinks:` subsection; it is ignored.
pub fn parse_wpctl_sinks(text: &str) -> Vec<StatusEntry> {
    let mut top = String::new();
    let mut section = String::new();
    let mut entries = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            top = line.trim().to_string();
            section.clear();
            continue;
        }
        let t = line.trim_start_matches(is_tree_char).trim_end();
        let prefix = &line[..line.len() - line.trim_start_matches(is_tree_char).len()];
        if prefix.contains("├─") || prefix.contains("└─") {
            section = t.trim_end_matches(':').trim().to_string();
            continue;
        }
        if top != "Audio" || section != "Sinks" {
            continue;
        }
        let (is_default, rest) = match t.strip_prefix('*') {
            Some(r) => (true, r.trim_start()),
            None => (false, t),
        };
        let Some((id, rest)) = rest.split_once(". ") else {
            continue;
        };
        let Ok(id) = id.trim().parse::<u32>() else {
            continue;
        };
        let name = match rest.rfind("[vol:") {
            Some(i) => &rest[..i],
            None => rest,
        }
        .trim();
        if name.is_empty() {
            continue;
        }
        entries.push(StatusEntry {
            id,
            text: name.to_string(),
            is_default,
        });
    }
    entries
}

/// Classify a sink from its description and (if known) its `node.name`.
/// The node name is reliable (`bluez_output.…`, `….hdmi-stereo`,
/// `alsa_output.usb-…`); descriptions of Bluetooth sinks are just the
/// device name, so without a node name they end up as `Other`.
pub fn classify_sink(description: &str, node_name: Option<&str>) -> SinkKind {
    let d = description.to_ascii_lowercase();
    let n = node_name.unwrap_or("").to_ascii_lowercase();
    if n.starts_with("bluez_output.") || n.starts_with("bluez_sink.") || d.contains("bluetooth") {
        SinkKind::Bluetooth
    } else if n.contains("hdmi")
        || n.contains("displayport")
        || d.contains("hdmi")
        || d.contains("displayport")
    {
        SinkKind::Hdmi
    } else if n.starts_with("alsa_output.usb-") || d.contains("usb") {
        SinkKind::Usb
    } else if n.contains("analog")
        || d.contains("analog")
        || d.contains("speaker")
        || d.contains("headphone")
    {
        SinkKind::Analog
    } else {
        SinkKind::Other
    }
}

/// Merge `wpctl status` (descriptions) with `wpctl status --name` (node
/// names) by id.
pub fn merge_sinks(described: &[StatusEntry], named: &[StatusEntry]) -> Vec<Sink> {
    described
        .iter()
        .map(|e| {
            let node_name = named.iter().find(|n| n.id == e.id).map(|n| n.text.clone());
            Sink {
                id: e.id,
                kind: classify_sink(&e.text, node_name.as_deref()),
                name: e.text.clone(),
                node_name,
                is_default: e.is_default,
                through: None,
            }
        })
        .collect()
}

/// List audio outputs. Runs `wpctl status` and `wpctl status --name`
/// (the second is optional; without it Bluetooth sinks classify as Other).
pub fn sinks(r: &mut dyn Runner) -> Result<Vec<Sink>> {
    let out = r.run_ok(&Cmd::new("wpctl").arg("status"))?;
    let described = parse_wpctl_sinks(&out.stdout);
    let named = match r.run(&Cmd::new("wpctl").args(["status", "--name"])) {
        Ok(o) if o.success() => parse_wpctl_sinks(&o.stdout),
        _ => Vec::new(),
    };
    Ok(merge_sinks(&described, &named))
}

/// The HDMI sinks of `pactl list sinks` that have no display. Some cards
/// have a sink for every port, whether something is plugged in or not.
fn without_display(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut name, mut empty) = ("", None);
    for line in text.lines().map(str::trim) {
        if line.starts_with("Sink #") {
            (name, empty) = ("", None);
        } else if let Some(n) = line.strip_prefix("Name: ") {
            name = n;
        } else if line.contains("(type: HDMI") {
            let none = line.ends_with(", not available)");
            empty = Some(empty.unwrap_or(true) && none);
        } else if line.starts_with("Active Port:") && empty == Some(true) {
            found.push(name);
        }
    }
    found
}

/// Every output the sound can go to: the sinks there are, and those that
/// appear when one of the `cards` is switched over ([`Sink::through`]).
/// HDMI ports without a display are left out. The TV comes first, so that
/// the list stays as it is when a card is switched over.
pub fn outputs(r: &mut dyn Runner, cards: &[Card]) -> Result<Vec<Sink>> {
    let mut all = sinks(r)?;
    if all.iter().any(|s| s.kind == SinkKind::Hdmi)
        && let Ok(list) = r.run_ok(&Cmd::new("pactl").args(["list", "sinks"]))
    {
        let empty = without_display(&list.stdout);
        all.retain(|s| s.is_default || !empty.contains(&s.key()));
    }
    all.extend(switchable(cards));
    all.sort_by_key(|s| s.kind != SinkKind::Hdmi);
    Ok(all)
}

/// Make `sink` the output for everything, and switch its card over first if
/// it has to be.
pub fn use_sink(r: &mut dyn Runner, sink: &Sink) -> Result<()> {
    let Some((card, profile)) = &sink.through else {
        return set_default_sink(r, sink.id);
    };
    set_card_profile(r, card, profile)?;
    // The new output appears within a moment.
    for _ in 0..30 {
        if let Some(s) = sinks(r)?.iter().find(|s| s.key() == sink.key()) {
            return set_default_sink(r, s.id);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(Error::msg("the sound output did not appear"))
}

/// Bring the sound to `sink`, as far as WirePlumber has not done it by now:
/// it switches a card over by itself when the TV comes (see
/// `52-catostv-tv-first.conf`), and to the format the user picked.
pub fn bring_to(r: &mut dyn Runner, sink: &Sink) -> Result<()> {
    if sink.through.is_none() {
        return use_sink(r, sink);
    }
    let cards = cards(r)?;
    let now = outputs(r, &cards)?;
    let there = |s: &&Sink| s.kind == sink.kind && s.through.is_none();
    let same = |s: &&Sink| s.key() == sink.key();
    match now.iter().find(there).or_else(|| now.iter().find(same)) {
        Some(s) if !s.is_default => use_sink(r, s),
        _ => Ok(()),
    }
}

/// Make sink `id` the default output (`wpctl set-default ID`). WirePlumber
/// remembers the choice across restarts (`default-nodes` state file).
pub fn set_default_sink(r: &mut dyn Runner, id: u32) -> Result<()> {
    r.run_ok(&Cmd::new("wpctl").args(["set-default", &id.to_string()]))?;
    Ok(())
}

/// Where the sound should go after the outputs changed from `before` to
/// `now` (`before` is empty at the start); `None` leaves it where it is:
///
/// * to Bluetooth headphones or a speaker that have just connected;
/// * else to the output the user has `chosen` (its [`Sink::key`]);
/// * else to the TV.
///
/// Nothing moves while nothing has come or gone, so an output that was
/// picked with another program stays.
pub fn route_on_change<'a>(
    before: &[Sink],
    now: &'a [Sink],
    chosen: Option<&str>,
) -> Option<&'a Sink> {
    let has = |list: &[Sink], s: &Sink| list.iter().any(|x| x.key() == s.key());
    let bluetooth = |s: &Sink| s.kind == SinkKind::Bluetooth;
    if let Some(new) = now.iter().find(|s| bluetooth(s) && !has(before, s)) {
        return (!new.is_default).then_some(new);
    }
    if now.iter().all(|s| has(before, s)) && before.iter().all(|s| has(now, s)) {
        return None;
    }
    let current = now.iter().find(|s| s.is_default);
    if current.is_some_and(bluetooth) {
        return None;
    }
    if let Some(s) = now.iter().find(|s| Some(s.key()) == chosen) {
        return (!s.is_default).then_some(s);
    }
    if current.is_some_and(|s| s.kind == SinkKind::Hdmi) {
        return None;
    }
    now.iter().find(|s| s.kind == SinkKind::Hdmi)
}

// ---------------------------------------------------------------------------
// Card profiles (pactl, via pipewire-pulse)
// ---------------------------------------------------------------------------
//
// On many PCs the HDMI sink does not exist until the sound card's *profile*
// is switched to an HDMI output profile (e.g. the GPU's HDMI audio card
// starts on `off` or `pro-audio`, or an Intel card on `analog-stereo`).
// `wpctl set-profile DEVICE_ID INDEX` exists but needs the numeric profile
// index, which only `wpctl inspect`/`pw-dump` (JSON) expose; `pactl list
// cards` prints names, availability and priority as text, so CatosTV uses
// `pactl` for this:
//
//   pactl list cards                               → parse_pactl_cards
//   pactl set-card-profile CARD_NAME PROFILE_NAME  → set_card_profile
//
// `outputs()` lists the outputs a card could have as well, and `use_sink()`
// switches the card over when one of them is picked. WirePlumber itself takes
// the TV whenever it is there, unless the user picked something else
// (`52-catostv-tv-first.conf`).

/// One profile line of `pactl list cards`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardProfile {
    /// e.g. `output:hdmi-stereo-extra1`
    pub name: String,
    /// e.g. `Digital Stereo (HDMI 2) Output`
    pub description: String,
    pub sinks: u32,
    pub sources: u32,
    pub priority: u32,
    /// `available: no` means nothing is plugged into that port (no ELD).
    pub available: bool,
}

impl CardProfile {
    /// An output profile that creates an HDMI/DisplayPort sink.
    pub fn is_hdmi_output(&self) -> bool {
        self.sinks > 0 && self.name.to_ascii_lowercase().contains("hdmi")
    }

    /// What it plays on, without what it records: `hdmi-stereo` of
    /// `output:hdmi-stereo+input:analog-stereo`.
    fn output(&self) -> Option<&str> {
        self.name.split('+').find_map(|p| p.strip_prefix("output:"))
    }

    fn kind(&self) -> Option<SinkKind> {
        if self.is_hdmi_output() {
            Some(SinkKind::Hdmi)
        } else if self.output()?.starts_with("analog") {
            Some(SinkKind::Analog)
        } else {
            None
        }
    }
}

/// One card of `pactl list cards`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Card {
    pub index: u32,
    /// e.g. `alsa_card.pci-0000_01_00.1` (argument for `set-card-profile`).
    pub name: String,
    /// `device.description` property, e.g. "HDA NVidia".
    pub description: String,
    pub profiles: Vec<CardProfile>,
    pub active_profile: String,
}

/// Parse a profile line, e.g.
/// `output:hdmi-stereo: Digital Stereo (HDMI) Output (sinks: 1, sources: 0, priority: 5900, available: no)`.
fn parse_profile_line(t: &str) -> Option<CardProfile> {
    let (name, rest) = t.split_once(": ")?;
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let open = rest.rfind(" (sinks:")?;
    let description = rest[..open].trim().to_string();
    let attrs = rest[open + 2..].trim_end().trim_end_matches(')');
    let mut p = CardProfile {
        name: name.to_string(),
        description,
        sinks: 0,
        sources: 0,
        priority: 0,
        available: true, // older servers print no `available` field
    };
    for kv in attrs.split(',') {
        let Some((k, v)) = kv.split_once(':') else {
            continue;
        };
        let v = v.trim();
        match k.trim() {
            "sinks" => p.sinks = v.parse().unwrap_or(0),
            "sources" => p.sources = v.parse().unwrap_or(0),
            "priority" => p.priority = v.parse().unwrap_or(0),
            "available" => p.available = v != "no",
            _ => {}
        }
    }
    Some(p)
}

/// Parse `pactl list cards` (English output, PulseAudio 15+/pipewire-pulse).
pub fn parse_pactl_cards(text: &str) -> Vec<Card> {
    let mut cards: Vec<Card> = Vec::new();
    let mut in_profiles = false;
    for raw in text.lines() {
        let t = raw.trim();
        if let Some(n) = t.strip_prefix("Card #") {
            cards.push(Card {
                index: n.trim().parse().unwrap_or(0),
                ..Card::default()
            });
            in_profiles = false;
            continue;
        }
        let Some(card) = cards.last_mut() else {
            continue;
        };
        if t == "Profiles:" {
            in_profiles = true;
            continue;
        }
        if let Some(v) = t.strip_prefix("Active Profile:") {
            card.active_profile = v.trim().to_string();
            in_profiles = false;
            continue;
        }
        if t.ends_with(':') && !t.contains(' ') {
            // Another block header (Properties:, Ports:, …).
            in_profiles = false;
            continue;
        }
        if in_profiles {
            if let Some(p) = parse_profile_line(t) {
                card.profiles.push(p);
            }
            continue;
        }
        if let Some(v) = t.strip_prefix("Name:")
            && card.name.is_empty()
        {
            card.name = v.trim().to_string();
        } else if let Some(v) = t.strip_prefix("device.description = ")
            && card.description.is_empty()
        {
            card.description = v.trim().trim_matches('"').to_string();
        }
    }
    cards
}

/// A card profile switch CatosTV could offer ("Use TV speakers").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSwitch {
    pub card: String,
    pub card_description: String,
    pub profile: String,
    pub profile_description: String,
    pub active: bool,
}

/// Numbers of outputs that are not there yet start here; PipeWire counts
/// from zero.
const SWITCHED: u32 = 1 << 31;

/// The outputs that appear when a card is switched over: its speakers while
/// it plays on the TV, the TV while it plays on the speakers.
fn switchable(cards: &[Card]) -> Vec<Sink> {
    let mut out: Vec<Sink> = Vec::new();
    for c in cards {
        let now = c.profiles.iter().find(|p| p.name == c.active_profile);
        for kind in [SinkKind::Hdmi, SinkKind::Analog] {
            if now.is_some_and(|p| p.kind() == Some(kind)) {
                continue;
            }
            let best = c
                .profiles
                .iter()
                .filter(|p| p.available && p.kind() == Some(kind))
                .max_by_key(|p| (p.name.contains("hdmi-stereo"), p.priority));
            let Some((p, output)) = best.and_then(|p| Some((p, p.output()?))) else {
                continue;
            };
            // "Digital Stereo (HDMI) Output + Analog Stereo Input", "Analog
            // Stereo Duplex".
            let what = p.description.split(" Output").next().unwrap_or_default();
            let what = what.trim_end_matches(" Duplex");
            let card = c.name.strip_prefix("alsa_card.").unwrap_or(&c.name);
            out.push(Sink {
                id: SWITCHED + out.len() as u32,
                name: format!("{} {what}", c.description),
                node_name: Some(format!("alsa_output.{card}.{output}")),
                is_default: false,
                kind,
                through: Some((c.name.clone(), p.name.clone())),
            });
        }
    }
    out
}

pub fn hdmi_candidates(cards: &[Card]) -> Vec<ProfileSwitch> {
    let mut out = Vec::new();
    for c in cards {
        let mut profiles: Vec<&CardProfile> = c
            .profiles
            .iter()
            .filter(|p| p.is_hdmi_output() && p.available)
            .collect();
        // Plain PCM stereo first (works with every TV; AC3/DTS passthrough
        // profiles need encoder plugins), then PipeWire's own priority.
        let stereo = |p: &CardProfile| p.name.contains("hdmi-stereo");
        profiles.sort_by(|a, b| stereo(b).cmp(&stereo(a)).then(b.priority.cmp(&a.priority)));
        out.extend(profiles.into_iter().map(|p| ProfileSwitch {
            card: c.name.clone(),
            card_description: c.description.clone(),
            profile: p.name.clone(),
            profile_description: p.description.clone(),
            active: p.name == c.active_profile,
        }));
    }
    out
}

/// The best profile switch that would create an HDMI sink, or `None` if a
/// card already uses an HDMI profile or no HDMI port has a display attached
/// (`available: no`). Picks, on the first card that has one, an available
/// HDMI output profile: plain stereo before surround/passthrough, then
/// highest priority.
pub fn hdmi_profile_hint(cards: &[Card]) -> Option<ProfileSwitch> {
    let already = cards.iter().any(|c| {
        c.profiles
            .iter()
            .any(|p| p.name == c.active_profile && p.is_hdmi_output())
    });
    if already {
        return None;
    }
    hdmi_candidates(cards).into_iter().next()
}

/// List cards (`pactl list cards`).
pub fn cards(r: &mut dyn Runner) -> Result<Vec<Card>> {
    let out = r.run_ok(&Cmd::new("pactl").args(["list", "cards"]))?;
    Ok(parse_pactl_cards(&out.stdout))
}

/// Every available HDMI output profile on every card, best first per card.
pub fn hdmi_profiles(r: &mut dyn Runner) -> Result<Vec<ProfileSwitch>> {
    Ok(hdmi_candidates(&cards(r)?))
}

/// A card or profile name safe to pass as an argv element.
pub fn is_valid_pa_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:+@".contains(c))
}

/// `pactl set-card-profile CARD PROFILE`.
pub fn set_card_profile(r: &mut dyn Runner, card: &str, profile: &str) -> Result<()> {
    if !is_valid_pa_name(card) || !is_valid_pa_name(profile) {
        return Err(Error::msg("invalid sound card or profile name"));
    }
    r.run_ok(&Cmd::new("pactl").args(["set-card-profile", card, profile]))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::{Output, fake::FakeRunner};

    #[test]
    fn parse() {
        assert_eq!(
            parse_volume("Volume: 0.45\n"),
            Some(VolumeState {
                percent: 45,
                muted: false
            })
        );
        assert_eq!(
            parse_volume("Volume: 1.30 [MUTED]"),
            Some(VolumeState {
                percent: 100,
                muted: true
            })
        );
        assert_eq!(parse_volume("Volume: 0.004").unwrap().percent, 0);
        assert_eq!(parse_volume("garbage"), None);
    }

    #[test]
    fn mute_says_on_or_off() {
        for (was, arg, is) in [("0.40", "1", true), ("0.40 [MUTED]", "0", false)] {
            let mut r = FakeRunner::new();
            r.push(Output::ok(format!("Volume: {was}\n")));
            r.push(Output::ok(""));
            let now = if is { "0.40 [MUTED]" } else { "0.40" };
            r.push(Output::ok(format!("Volume: {now}\n")));
            assert_eq!(mute_pressed(&mut r).unwrap().muted, is);
            assert_eq!(
                r.seen[1].display(),
                format!("wpctl set-mute @DEFAULT_AUDIO_SINK@ {arg}")
            );
        }
    }

    #[test]
    fn one_press_of_mute_counts_once() {
        let (mut key, t) = (MuteKey::default(), Instant::now());
        let at = |ms| t + Duration::from_millis(ms);
        assert!(key.counts(at(0)));
        assert!(!key.counts(at(40)), "the same press by another way");
        assert!(key.counts(at(700)), "pressed again");
        // A key that is held and comes in again and again.
        assert!((1..50).all(|n| !key.counts(at(700 + 40 * n))));
        assert!(key.counts(at(3000)));
    }

    /// labwc repeats what a key does while it is held, 25 times a second
    /// after 0.6 s. Mute turned the sound off and on all the while.
    #[test]
    fn a_held_mute_key_is_not_repeated() {
        let rc = include_str!("../../../target-root/home/catostv/.config/labwc/rc.xml");
        assert!(rc.contains(r#"<keybind key="XF86AudioMute" onRelease="yes">"#));
    }

    #[test]
    fn step_uses_relative_change_with_limit() {
        let mut r = FakeRunner::new();
        r.push(Output::ok(""));
        r.push(Output::ok("Volume: 0.50"));
        let v = step(&mut r, -5).unwrap();
        assert_eq!(v.percent, 50);
        assert_eq!(
            r.seen[0].args,
            vec!["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%-"]
        );
        r.push(Output::ok(""));
        r.push(Output::ok(""));
        r.push(Output::ok("Volume: 0.55"));
        assert_eq!(step(&mut r, 5).unwrap().percent, 55);
        assert_eq!(r.seen[2].args[4], "5%+");
        // Up unmutes.
        assert_eq!(
            r.seen[3].args,
            vec!["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]
        );
        let mut r = FakeRunner::new();
        r.push(Output::ok(""));
        r.push(Output::ok("Volume: 0.95"));
        assert_eq!(set(&mut r, 95, false).unwrap().percent, 95);
        assert_eq!(
            r.seen[0].args,
            vec!["set-volume", "@DEFAULT_AUDIO_SINK@", "0.95"]
        );
        assert_eq!(r.seen.len(), 2);
    }

    const HDMI_STATUS: &str = "Audio\n ├─ Sinks:\n │ * 42. TV HDMI [vol: 1.00]\n ├─ Sources:\n";

    #[test]
    fn reaching_maximum_then_up_hands_off_to_tv() {
        let mut r = FakeRunner::new();
        for reply in ["Volume: 0.99", "", "", "Volume: 1.00"] {
            r.push(Output::ok(reply));
        }
        assert_eq!(
            step_with_tv(&mut r, VOLUME_STEP, Some("/dev/cec0"))
                .unwrap()
                .percent,
            100
        );
        assert!(r.seen.iter().all(|c| c.program == "wpctl"));
        assert_eq!(r.seen[1].args[4], "1%+");

        for _ in 0..2 {
            for reply in ["Volume: 1.00", HDMI_STATUS, HDMI_STATUS, ""] {
                r.push(Output::ok(reply));
            }
            assert_eq!(
                step_with_tv(&mut r, VOLUME_STEP, Some("/dev/cec0")).unwrap(),
                VolumeState {
                    percent: 100,
                    muted: false
                }
            );
        }
        let sent: Vec<_> = r.seen.iter().filter(|c| c.program == "cec-ctl").collect();
        assert_eq!(sent.len(), 2, "one TV press per Up after reaching 100%");
        assert!(
            sent.iter()
                .all(|c| **c == crate::cec::tv_volume_cmd("/dev/cec0", true))
        );
        assert_eq!(
            r.seen
                .iter()
                .filter(|c| c.args.first().is_some_and(|a| a == "set-volume"))
                .count(),
            1
        );
    }

    #[test]
    fn tv_handoff_keeps_mute_other_outputs_and_down_local() {
        for (before, status, delta, device) in [
            ("Volume: 1.00 [MUTED]", None, 1, Some("/dev/cec0")),
            (
                "Volume: 1.00",
                Some(
                    "Audio\n ├─ Sinks:\n │ * 9. Bluetooth headphones [vol: 1.00]\n │ 42. TV HDMI [vol: 1.00]\n ├─ Sources:\n",
                ),
                1,
                Some("/dev/cec0"),
            ),
            (
                "Volume: 1.00",
                Some("Audio\n ├─ Sinks:\n ├─ Sources:\n"),
                1,
                Some("/dev/cec0"),
            ),
            ("Volume: 1.00", None, -1, Some("/dev/cec0")),
            ("Volume: 1.00", None, 1, None),
        ] {
            let mut r = FakeRunner::new();
            if delta > 0 && device.is_some() {
                r.push(Output::ok(before));
                if let Some(status) = status {
                    r.push(Output::ok(status));
                    r.push(Output::ok(status));
                }
            }
            r.push(Output::ok(""));
            if delta > 0 {
                r.push(Output::ok(""));
            }
            r.push(Output::ok(if delta > 0 {
                "Volume: 1.00"
            } else {
                "Volume: 0.99"
            }));
            let v = step_with_tv(&mut r, delta, device).unwrap();
            assert_eq!(v.percent, if delta > 0 { 100 } else { 99 });
            assert!(!v.muted);
            assert!(r.seen.iter().all(|c| c.program == "wpctl"));
            let set = r
                .seen
                .iter()
                .find(|c| c.args.first().is_some_and(|a| a == "set-volume"))
                .unwrap();
            assert_eq!(set.args[4], if delta > 0 { "1%+" } else { "1%-" });
        }
    }

    #[test]
    fn tv_volume_failure_is_reported() {
        let mut r = FakeRunner::new();
        for reply in ["Volume: 1.00", HDMI_STATUS, HDMI_STATUS] {
            r.push(Output::ok(reply));
        }
        r.push(Output::failed(1, "CEC transmit failed"));
        let err = step_with_tv(&mut r, 1, Some("/dev/cec0")).unwrap_err();
        assert!(err.to_string().contains("CEC transmit failed"));
        assert_eq!(
            r.seen.len(),
            4,
            "no second adjustment after a failed TV command"
        );
    }

    /// `wpctl status` as posted on bbs.archlinux.org topic 305641
    /// (WirePlumber 0.5, PipeWire 1.4): Audio, Video and Settings sections
    /// as posted (a few device/source lines trimmed); the PipeWire header
    /// and client list are a placeholder in the same format.
    const STATUS: &str = "\
PipeWire 'pipewire-0' [1.4.2, user@host, cookie:1234]
 └─ Clients:
        33. WirePlumber                         [1.4.2, user@host, pid:1201]

Audio
 ├─ Devices:
 │      53. HDA NVidia                          [alsa]
 │      56. USB Audio                           [alsa]
 │      57. Built-in Audio                      [alsa]
 │
 ├─ Sinks:
 │      38. Yeti Stereo Microphone Analog Stereo [vol: 0.00]
 │      43. USB Audio Front Headphones          [vol: 1.00]
 │      45. USB Audio S/PDIF Output             [vol: 1.00]
 │      67. USB Audio Speakers                  [vol: 1.00]
 │  *  111. HDA NVidia Digital Stereo (HDMI 2)  [vol: 1.00]
 │
 ├─ Sources:
 │      44. USB Camera Analog Stereo            [vol: 1.00]
 │  *   46. Yeti Stereo Microphone Analog Stereo [vol: 1.00]
 │
 ├─ Filters:
 │
 └─ Streams:

Video
 ├─ Devices:
 │      60. USB Camera                          [v4l2]
 ├─ Sinks:
 │      99. Not An Audio Sink
 ├─ Sources:
 ├─ Filters:
 └─ Streams:

Settings
 └─ Default Configured Devices:
         0. Audio/Sink    alsa_output.pci-0000_01_00.1.hdmi-stereo-extra1
";

    /// Same layout with node names (`wpctl status --name`); CONSTRUCTED
    /// from STATUS using the node-name patterns PipeWire's ALSA monitor
    /// assigns. The ` MUTED` tag follows wpctl.c (` [vol: %.2f MUTED]`).
    const STATUS_NAMES: &str = "\
Audio
 ├─ Sinks:
 │      38. alsa_output.usb-Blue_Microphones_Yeti_Stereo_Microphone_REV8-00.analog-stereo [vol: 0.00]
 │      43. alsa_output.usb-Generic_USB_Audio-00.HiFi__Headphones__sink [vol: 1.00]
 │      45. alsa_output.usb-Generic_USB_Audio-00.HiFi__SPDIF__sink [vol: 1.00]
 │      67. alsa_output.usb-Generic_USB_Audio-00.HiFi__Speaker__sink [vol: 1.00 MUTED]
 │  *  111. alsa_output.pci-0000_01_00.1.hdmi-stereo-extra1 [vol: 1.00]
 ├─ Sources:
";

    /// Laptop with Bluetooth headphones as default; CONSTRUCTED in the
    /// format above.
    const STATUS_BT: &str = "\
Audio
 ├─ Sinks:
 │      48. Built-in Audio Analog Stereo        [vol: 0.40 MUTED]
 │      62. Built-in Audio Digital Stereo (HDMI) [vol: 1.00]
 │  *   70. WH-1000XM4                          [vol: 0.55]
 ├─ Sources:
";
    const STATUS_BT_NAMES: &str = "\
Audio
 ├─ Sinks:
 │      48. alsa_output.pci-0000_00_1f.3.analog-stereo [vol: 0.40 MUTED]
 │      62. alsa_output.pci-0000_00_1f.3.hdmi-stereo [vol: 1.00]
 │  *   70. bluez_output.AC_80_0A_12_34_56.1    [vol: 0.55]
 ├─ Sources:
";

    #[test]
    fn parses_only_audio_sinks() {
        let e = parse_wpctl_sinks(STATUS);
        let ids: Vec<u32> = e.iter().map(|s| s.id).collect();
        assert_eq!(ids, [38, 43, 45, 67, 111]);
        assert_eq!(e[0].text, "Yeti Stereo Microphone Analog Stereo");
        assert_eq!(e[4].text, "HDA NVidia Digital Stereo (HDMI 2)");
        assert!(e[4].is_default);
        assert!(!e[0].is_default);
        assert!(parse_wpctl_sinks("").is_empty());
        assert!(parse_wpctl_sinks("Audio\n ├─ Sinks:\n │  junk line\n").is_empty());
    }

    #[test]
    fn sinks_merge_names_and_classify() {
        let mut r = FakeRunner::new();
        r.push(Output::ok(STATUS));
        r.push(Output::ok(STATUS_NAMES));
        let s = sinks(&mut r).unwrap();
        assert_eq!(r.seen[0].args, vec!["status"]);
        assert_eq!(r.seen[1].args, vec!["status", "--name"]);
        let kinds: Vec<SinkKind> = s.iter().map(|x| x.kind).collect();
        assert_eq!(
            kinds,
            [
                SinkKind::Usb,
                SinkKind::Usb,
                SinkKind::Usb,
                SinkKind::Usb,
                SinkKind::Hdmi
            ]
        );
        assert_eq!(
            s[4].node_name.as_deref(),
            Some("alsa_output.pci-0000_01_00.1.hdmi-stereo-extra1")
        );
        assert_eq!(route_on_change(&[], &s, None), None, "already on the TV");
    }

    #[test]
    fn names_query_is_optional() {
        let mut r = FakeRunner::new();
        r.push(Output::ok(STATUS_BT));
        r.push(Output::failed(1, "Unknown option --name"));
        let s = sinks(&mut r).unwrap();
        assert!(s.iter().all(|x| x.node_name.is_none()));
        // Without node names the headphones are only "Other".
        assert_eq!(s[2].kind, SinkKind::Other);
        assert_eq!(s[0].kind, SinkKind::Analog);
        assert_eq!(s[1].kind, SinkKind::Hdmi);
        // Default "Other" is not protected → the TV.
        assert_eq!(route_on_change(&[], &s, None).map(|s| s.id), Some(62));
    }

    fn sink(id: u32, kind: SinkKind, is_default: bool) -> Sink {
        Sink {
            id,
            name: format!("sink {id}"),
            node_name: Some(format!("node{id}")),
            is_default,
            kind,
            through: None,
        }
    }

    fn goes_to(before: &[Sink], now: &[Sink], chosen: Option<&str>) -> Option<u32> {
        route_on_change(before, now, chosen).map(|s| s.id)
    }

    #[test]
    fn bluetooth_takes_the_sound_and_gives_it_back() {
        use SinkKind::*;
        let tv = [sink(53, Hdmi, true)];
        let buds = [sink(53, Hdmi, true), sink(65, Bluetooth, false)];
        assert_eq!(goes_to(&tv, &buds, None), Some(65), "buds connect");
        assert_eq!(goes_to(&buds, &buds, None), None, "nothing changed");
        // Disconnected: WirePlumber may fall back to another output.
        let after = [sink(53, Hdmi, false), sink(54, Analog, true)];
        let had = [
            sink(53, Hdmi, false),
            sink(54, Analog, false),
            sink(65, Bluetooth, true),
        ];
        assert_eq!(goes_to(&had, &after, None), Some(53), "back to the TV");
        assert_eq!(goes_to(&had, &after, Some("node54")), None, "or not");
        assert_eq!(goes_to(&had, &tv, None), None);
        // At start-up (nothing known yet) connected buds get the sound, and
        // keep it whatever else comes.
        assert_eq!(goes_to(&[], &buds, None), Some(65));
        assert_eq!(goes_to(&had[1..], &had, Some("node54")), None);
    }

    #[test]
    fn the_tv_has_the_sound_unless_the_user_chose_something_else() {
        use SinkKind::*;
        let speakers = [sink(54, Analog, true)];
        let both = [sink(54, Analog, true), sink(53, Hdmi, false)];
        assert_eq!(goes_to(&[], &both, None), Some(53), "at the start");
        assert_eq!(goes_to(&speakers, &both, None), Some(53), "it comes on");
        assert_eq!(goes_to(&both, &both, None), None, "it has been left");
        assert_eq!(goes_to(&both, &speakers, None), None, "it goes off");

        // The user wants the speakers: at the start too, and when the TV
        // comes and goes.
        let on_tv = [sink(54, Analog, false), sink(53, Hdmi, true)];
        assert_eq!(goes_to(&[], &on_tv, Some("node54")), Some(54));
        assert_eq!(goes_to(&speakers, &both, Some("node54")), None);
        // What they chose is not there (a USB sound card at home): the TV.
        assert_eq!(goes_to(&[], &both, Some("node99")), Some(53));
        assert_eq!(goes_to(&[], &[], None), None);
    }

    #[test]
    fn classify_examples() {
        assert_eq!(
            classify_sink(
                "GA102 High Definition Audio Controller Digital Stereo (HDMI)",
                None
            ),
            SinkKind::Hdmi
        );
        assert_eq!(
            classify_sink(
                "Navi 21 HDMI/DP Audio",
                Some("alsa_output.pci-0000_03_00.1.hdmi-stereo")
            ),
            SinkKind::Hdmi
        );
        assert_eq!(
            classify_sink("Built-in Audio Analog Stereo", None),
            SinkKind::Analog
        );
        assert_eq!(
            classify_sink("Digital Stereo (IEC958)", None),
            SinkKind::Other
        );
    }

    #[test]
    fn set_default_argv() {
        let mut r = FakeRunner::new();
        set_default_sink(&mut r, 62).unwrap();
        assert_eq!(r.seen[0].display(), "wpctl set-default 62");
    }

    /// `pactl list cards` (pipewire-pulse): card #49 (NVIDIA) is from
    /// bbs.archlinux.org topic 297827 (Ports trimmed, Properties shortened);
    /// card #50 (Intel analog + HDMI) is CONSTRUCTED in the same format.
    const CARDS: &str = "\
Card #49
\tName: alsa_card.pci-0000_01_00.1
\tDriver: alsa
\tOwner Module: n/a
\tProperties:
\t\tdevice.description = \"HDA NVidia\"
\t\tdevice.name = \"alsa_card.pci-0000_01_00.1\"
\tProfiles:
\t\toff: Off (sinks: 0, sources: 0, priority: 0, available: yes)
\t\toutput:hdmi-stereo: Digital Stereo (HDMI) Output (sinks: 1, sources: 0, priority: 5900, available: no)
\t\toutput:hdmi-surround: Digital Surround 5.1 (HDMI) Output (sinks: 1, sources: 0, priority: 800, available: no)
\t\toutput:hdmi-surround71: Digital Surround 7.1 (HDMI) Output (sinks: 1, sources: 0, priority: 800, available: no)
\t\toutput:hdmi-ac3-surround: Digital Surround 5.1 (HDMI/AC3) Output (sinks: 1, sources: 0, priority: 100, available: yes)
\t\tpro-audio: Pro Audio (sinks: 1, sources: 0, priority: 1, available: yes)
\tActive Profile: pro-audio
\tPorts:
\t\thdmi-output-0: HDMI / DisplayPort (type: HDMI, priority: 5900, latency offset: 0 usec, availability group: Legacy 1, not available)
\t\t\tProperties:
\t\t\t\tport.type = \"hdmi\"
\t\t\tPart of profile(s): output:hdmi-stereo, output:hdmi-surround, output:hdmi-surround71

Card #50
\tName: alsa_card.pci-0000_00_1f.3
\tDriver: alsa
\tProperties:
\t\tdevice.description = \"Built-in Audio\"
\tProfiles:
\t\toff: Off (sinks: 0, sources: 0, priority: 0, available: yes)
\t\toutput:analog-stereo+input:analog-stereo: Analog Stereo Duplex (sinks: 1, sources: 1, priority: 6565, available: yes)
\t\toutput:hdmi-stereo: Digital Stereo (HDMI) Output (sinks: 1, sources: 0, priority: 5900, available: yes)
\t\toutput:hdmi-stereo+input:analog-stereo: Digital Stereo (HDMI) Output + Analog Stereo Input (sinks: 1, sources: 1, priority: 5965, available: yes)
\t\tinput:analog-stereo: Analog Stereo Input (sinks: 0, sources: 1, priority: 65, available: yes)
\tActive Profile: output:analog-stereo+input:analog-stereo
\tPorts:
\t\tanalog-output-speaker: Speakers (type: Speaker, priority: 10000, latency offset: 0 usec, availability unknown)
";

    #[test]
    fn parses_cards() {
        let c = parse_pactl_cards(CARDS);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].index, 49);
        assert_eq!(c[0].name, "alsa_card.pci-0000_01_00.1");
        assert_eq!(c[0].description, "HDA NVidia");
        assert_eq!(c[0].active_profile, "pro-audio");
        assert_eq!(c[0].profiles.len(), 6);
        let p = &c[0].profiles[1];
        assert_eq!(p.name, "output:hdmi-stereo");
        assert_eq!(p.description, "Digital Stereo (HDMI) Output");
        assert_eq!(
            (p.sinks, p.sources, p.priority, p.available),
            (1, 0, 5900, false)
        );
        assert!(p.is_hdmi_output());
        assert!(!c[0].profiles[0].is_hdmi_output());
        assert_eq!(
            c[1].profiles[1].name,
            "output:analog-stereo+input:analog-stereo"
        );
        assert_eq!(c[1].profiles[1].sources, 1);
        assert!(parse_pactl_cards("garbage\n\tProfiles:\n").is_empty());
    }

    #[test]
    fn hdmi_hint_picks_available_highest_priority() {
        let c = parse_pactl_cards(CARDS);
        let hint = hdmi_profile_hint(&c).unwrap();
        // NVIDIA: only the AC3 profile is available (TV attached there).
        assert_eq!(hint.card, "alsa_card.pci-0000_01_00.1");
        assert_eq!(hint.profile, "output:hdmi-ac3-surround");
        assert_eq!(hint.card_description, "HDA NVidia");

        let all = hdmi_candidates(&c);
        let names: Vec<&str> = all.iter().map(|p| p.profile.as_str()).collect();
        assert_eq!(
            names,
            [
                "output:hdmi-ac3-surround",
                "output:hdmi-stereo+input:analog-stereo",
                "output:hdmi-stereo"
            ]
        );

        // Stereo is preferred over a higher-priority surround profile.
        let mut surround_first = c[0].clone();
        for p in &mut surround_first.profiles {
            p.available = true;
        }
        surround_first.profiles[2].priority = 9000;
        assert_eq!(
            hdmi_profile_hint(&[surround_first]).unwrap().profile,
            "output:hdmi-stereo"
        );

        // A card already on an HDMI profile → no hint.
        let mut on_hdmi = c.clone();
        on_hdmi[1].active_profile = "output:hdmi-stereo".into();
        assert_eq!(hdmi_profile_hint(&on_hdmi), None);
    }

    /// A laptop's card that has been switched to the TV.
    fn on_the_tv(cards: &[Card]) -> Vec<Card> {
        let mut c = cards.to_vec();
        c[1].active_profile = "output:hdmi-stereo+input:analog-stereo".into();
        c
    }

    #[test]
    fn a_card_that_has_to_be_switched_over_offers_both() {
        let mut c = parse_pactl_cards(CARDS);
        c.remove(0);
        // It plays on the speakers: the TV can be picked, with its microphone
        // left as it is.
        let [tv] = switchable(&c).try_into().unwrap();
        assert_eq!(tv.name, "Built-in Audio Digital Stereo (HDMI)");
        assert_eq!(tv.key(), "alsa_output.pci-0000_00_1f.3.hdmi-stereo");
        assert_eq!((tv.kind, tv.is_default), (SinkKind::Hdmi, false));
        let card = "alsa_card.pci-0000_00_1f.3".to_string();
        let profile = "output:hdmi-stereo+input:analog-stereo".to_string();
        assert_eq!(tv.through, Some((card, profile)));
        // …and the other way round.
        let both = on_the_tv(&parse_pactl_cards(CARDS));
        let list = switchable(&both[1..]);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Built-in Audio Analog Stereo");
        assert_eq!(list[0].key(), "alsa_output.pci-0000_00_1f.3.analog-stereo");
        assert_eq!(list[0].kind, SinkKind::Analog);
        // No TV: nothing to offer but what there is.
        for p in &mut c[0].profiles {
            p.available &= !p.is_hdmi_output();
        }
        assert_eq!(switchable(&c), []);
        // Two cards: no number twice.
        let all = switchable(&parse_pactl_cards(CARDS));
        assert_eq!(all.len(), 2);
        assert_ne!(all[0].id, all[1].id);
    }

    #[test]
    fn the_list_of_outputs_keeps_its_order() {
        let mut cards = parse_pactl_cards(CARDS);
        cards.remove(0);
        let names = |cards: &[Card], id: u32, real: &str| {
            let status = format!("Audio\n ├─ Sinks:\n │  *  {id}. {real}\n");
            let mut r = FakeRunner::new();
            r.push(Output::ok(&status));
            r.push(Output::ok(&status));
            let all = outputs(&mut r, cards).unwrap();
            all.iter().map(|s| s.key().to_string()).collect::<Vec<_>>()
        };
        let card = "alsa_output.pci-0000_00_1f.3";
        let (tv, speakers) = (
            format!("{card}.hdmi-stereo"),
            format!("{card}.analog-stereo"),
        );
        let want = [tv.clone(), speakers.clone()];
        assert_eq!(names(&cards, 40, &speakers), want);
        cards[0].active_profile = "output:hdmi-stereo".into();
        assert_eq!(names(&cards, 41, &tv), want);
    }

    #[test]
    fn picking_such_an_output_switches_the_card() {
        let cards = parse_pactl_cards(CARDS);
        let tv = &switchable(&cards[1..])[0];
        let mut r = FakeRunner::new();
        r.push(Output::ok("")); // set-card-profile
        r.push(Output::ok("Audio\n ├─ Sinks:\n")); // not there yet
        r.push(Output::ok(""));
        r.push(Output::ok(STATUS_BT));
        r.push(Output::ok(STATUS_BT_NAMES));
        use_sink(&mut r, tv).unwrap();
        let seen: Vec<String> = r.seen.iter().map(Cmd::display).collect();
        assert_eq!(
            seen[0],
            "pactl set-card-profile alsa_card.pci-0000_00_1f.3 \
             output:hdmi-stereo+input:analog-stereo"
        );
        assert_eq!(seen.last().unwrap(), "wpctl set-default 62");
        // One that is there is simply taken.
        let mut r = FakeRunner::new();
        use_sink(&mut r, &sink(53, SinkKind::Hdmi, false)).unwrap();
        assert_eq!(r.seen[0].display(), "wpctl set-default 53");
        assert_eq!(r.seen.len(), 1);
    }

    #[test]
    fn wireplumber_is_left_to_it_where_it_was_quicker() {
        let mut cards = parse_pactl_cards(CARDS);
        cards.remove(0);
        let tv = switchable(&cards).remove(0);
        let wpctl = |lines: &str| format!("Audio\n ├─ Sinks:\n{lines}");
        let speakers = "alsa_output.pci-0000_00_1f.3.analog-stereo";
        let surround = "alsa_output.pci-0000_00_1f.3.hdmi-surround";
        // What is run after the cards and the sinks have been read.
        let then = |active: &str, star: &str, sink: &str| {
            let card = CARDS.split("\n\n").last().unwrap();
            let now = "Active Profile: output:analog-stereo+input:analog-stereo";
            let mut r = FakeRunner::new();
            r.push(Output::ok(
                card.replace(now, &format!("Active Profile: {active}")),
            ));
            r.push(Output::ok(wpctl(&format!(" │ {star} 40. {sink}\n"))));
            r.push(Output::ok(wpctl(&format!(" │ {star} 40. {sink}\n"))));
            r.default = Output::failed(1, "that is enough");
            let _ = bring_to(&mut r, &tv);
            let seen: Vec<String> = r.seen.iter().map(Cmd::display).collect();
            seen.into_iter()
                .find(|c| c.contains("set-"))
                .unwrap_or_default()
        };
        // It has switched over, in the format the user chose before.
        let surround_profile = "output:hdmi-surround";
        assert_eq!(then(surround_profile, "*", surround), "");
        // …but another card still has the sound.
        assert_eq!(
            then(surround_profile, " ", surround),
            "wpctl set-default 40"
        );
        // It has not.
        assert_eq!(
            then("output:analog-stereo+input:analog-stereo", "*", speakers),
            "pactl set-card-profile alsa_card.pci-0000_00_1f.3 \
             output:hdmi-stereo+input:analog-stereo"
        );
    }

    /// A newer laptop (UCM): one profile with the speakers and every HDMI
    /// port at once. CONSTRUCTED after `pactl list sinks` of PipeWire 1.6.
    const SINKS_UCM: &str = "\
Sink #61
\tState: SUSPENDED
\tName: alsa_output.pci-0000_00_1f.3.HiFi__HDMI3__sink
\tDescription: HDMI / DisplayPort 3 Output
\tPorts:
\t\t[Out] HDMI3: HDMI / DisplayPort 3 Output (type: HDMI, priority: 700, not available)
\tActive Port: [Out] HDMI3
\tFormats:
\t\tpcm

Sink #62
\tName: alsa_output.pci-0000_00_1f.3.HiFi__HDMI1__sink
\tPorts:
\t\t[Out] HDMI1: HDMI / DisplayPort 1 Output (type: HDMI, priority: 500, available)
\tActive Port: [Out] HDMI1

Sink #63
\tName: alsa_output.pci-0000_00_1f.3.HiFi__Speaker__sink
\tPorts:
\t\t[Out] Speaker: Speaker (type: Speaker, priority: 100, not available)
\tActive Port: [Out] Speaker
";

    #[test]
    fn hdmi_ports_without_a_display_are_no_outputs() {
        let names = ["HDMI3", "HDMI1", "Speaker"];
        let list = |names: &[String; 3]| {
            let [a, b, c] = names;
            format!("Audio\n ├─ Sinks:\n │      61. {a}\n │      62. {b}\n │  *   63. {c}\n")
        };
        let mut r = FakeRunner::new();
        r.push(Output::ok(list(&names.map(|n| format!("{n} Output")))));
        r.push(Output::ok(list(&names.map(|n| {
            format!("alsa_output.pci-0000_00_1f.3.HiFi__{n}__sink")
        }))));
        r.push(Output::ok(SINKS_UCM));
        let out = outputs(&mut r, &[]).unwrap();
        let ids: Vec<u32> = out.iter().map(|s| s.id).collect();
        // The speakers stay whatever their plug says: not every computer
        // knows.
        assert_eq!(ids, [62, 63]);
        assert_eq!(goes_to(&[], &out, None), Some(62), "the port with the TV");
    }

    /// WirePlumber and CatosTV agree on which output is the TV.
    #[test]
    fn wireplumber_takes_the_same_output_for_the_tv() {
        let rules = include_str!(
            "../../../target-root/home/catostv/.config/wireplumber/wireplumber.conf.d/52-catostv-tv-first.conf"
        );
        let order: Vec<&str> = rules
            .lines()
            .filter_map(|l| l.trim().strip_prefix('"')?.strip_suffix('"'))
            .collect();
        assert!(order.len() > 10);
        let c = &parse_pactl_cards(CARDS)[1];
        let available = |n: &str| c.profiles.iter().any(|p| p.name == n && p.available);
        let first = order.iter().find(|n| available(n)).unwrap();
        let ours = &switchable(std::slice::from_ref(c))[0];
        assert_eq!(ours.through.as_ref().unwrap().1, *first);
    }

    #[test]
    fn profile_commands() {
        let mut r = FakeRunner::new();
        r.push(Output::ok(CARDS));
        assert_eq!(hdmi_profiles(&mut r).unwrap().len(), 3);
        assert_eq!(r.seen[0].display(), "pactl list cards");
        set_card_profile(&mut r, "alsa_card.pci-0000_00_1f.3", "output:hdmi-stereo").unwrap();
        assert_eq!(
            r.seen[1].display(),
            "pactl set-card-profile alsa_card.pci-0000_00_1f.3 output:hdmi-stereo"
        );
        for (card, profile) in [
            ("", "x"),
            ("-h", "x"),
            ("card", "--help"),
            ("a b", "x"),
            ("card", "x;y"),
        ] {
            assert!(set_card_profile(&mut r, card, profile).is_err());
        }
        assert_eq!(r.seen.len(), 2);
    }
}
