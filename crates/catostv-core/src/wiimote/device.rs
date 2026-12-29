//! What the kernel and BlueZ call a Wii Remote, and what they say about it.
//!
//! The `hid-wiimote` driver makes one input device per part of the remote,
//! all named after it: the buttons are "Nintendo Wii Remote", the rest add a
//! suffix. Extensions come and go with their plug. The Balance Board, the
//! Wii U Pro Controller and the music controllers get names of the same
//! family but are not remotes; they stay with whoever reads them today.

/// The buttons' input device; the other parts add a suffix.
pub const NODE_NAME: &str = "Nintendo Wii Remote";

const NINTENDO: u16 = 0x057e;
/// "Nintendo RVL-CNT-01-TR": the Wii Remote Plus (MotionPlus built in).
const PRODUCT_PLUS: u16 = 0x0330;

/// A part of a Wii Remote CatosTV reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Node {
    /// Buttons and rumble.
    Core,
    Accel,
    Ir,
    MotionPlus,
    Nunchuk,
    Classic,
}

impl Node {
    pub const ALL: [Node; 6] = [
        Self::Core,
        Self::Accel,
        Self::Ir,
        Self::MotionPlus,
        Self::Nunchuk,
        Self::Classic,
    ];

    /// The part behind an input device name; `None` for every other device,
    /// the Balance Board and the Pro Controller included.
    pub fn of(name: &str) -> Option<Self> {
        let rest = name.trim().strip_prefix(NODE_NAME)?;
        Some(match rest {
            "" => Self::Core,
            " Accelerometer" => Self::Accel,
            " IR" => Self::Ir,
            " Motion Plus" => Self::MotionPlus,
            " Nunchuk" => Self::Nunchuk,
            " Classic Controller" => Self::Classic,
            _ => return None,
        })
    }
}

/// A Bluetooth device of the Wii family, by the name it reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Remote,
    RemotePlus,
    /// Wii U Pro Controller: an ordinary game controller to CatosTV.
    ProController,
    BalanceBoard,
}

impl Kind {
    pub fn of(name: &str) -> Option<Self> {
        Some(match name.trim() {
            "Nintendo RVL-CNT-01" => Self::Remote,
            "Nintendo RVL-CNT-01-TR" => Self::RemotePlus,
            "Nintendo RVL-CNT-01-UC" => Self::ProController,
            "Nintendo RVL-WBC-01" => Self::BalanceBoard,
            _ => return None,
        })
    }

    pub fn is_remote(self) -> bool {
        matches!(self, Self::Remote | Self::RemotePlus)
    }

    /// Product names, never translated.
    pub fn label(self) -> &'static str {
        match self {
            Self::Remote => "Wii Remote",
            Self::RemotePlus => "Wii Remote Plus",
            Self::ProController => "Wii U Pro Controller",
            Self::BalanceBoard => "Wii Balance Board",
        }
    }

    /// The revision the remote reports.
    pub fn revision(self) -> &'static str {
        match self {
            Self::Remote => "RVL-CNT-01",
            Self::RemotePlus => "RVL-CNT-01-TR",
            Self::ProController => "RVL-CNT-01-UC",
            Self::BalanceBoard => "RVL-WBC-01",
        }
    }
}

/// Is this Bluetooth name a Wii Remote (either generation)?
pub fn is_remote_name(name: &str) -> bool {
    Kind::of(name).is_some_and(Kind::is_remote)
}

/// Identity of the HID device behind a remote's input devices (its sysfs
/// `uevent`). Every part of one remote has the same one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hid {
    pub kind: Kind,
    /// Bluetooth address, lower case. Only used to match the remote with its
    /// pairing and battery; never logged.
    pub address: String,
}

/// Read a HID device's `uevent` (`HID_ID=0005:0000057E:00000306`,
/// `HID_NAME=…`, `HID_UNIQ=…`); `None` when it is not a Wii device.
pub fn parse_hid_uevent(text: &str) -> Option<Hid> {
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_default()
            .trim()
    };
    let mut id = field("HID_ID").split(':').skip(1);
    let mut hex = || u32::from_str_radix(id.next()?, 16).ok();
    let (vendor, product) = (hex()?, hex()?);
    if vendor != u32::from(NINTENDO) {
        return None;
    }
    let kind = Kind::of(field("HID_NAME")).or(match product {
        p if p == u32::from(PRODUCT_PLUS) => Some(Kind::RemotePlus),
        0x0306 => Some(Kind::Remote),
        _ => None,
    })?;
    Some(Hid {
        kind,
        address: field("HID_UNIQ").to_ascii_lowercase(),
    })
}

/// What is plugged into the remote (the driver's sysfs `extension`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Extension {
    #[default]
    None,
    Nunchuk,
    Classic,
    /// Something CatosTV does not use, or that the driver does not know.
    Other,
}

impl Extension {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "" | "none" => Self::None,
            "nunchuk" => Self::Nunchuk,
            "classic" => Self::Classic,
            _ => Self::Other,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Nunchuk => "nunchuk",
            Self::Classic => "classic",
            Self::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Nunchuk => "Nunchuk",
            Self::Classic => "Classic Controller",
            Self::Other => "Unknown extension",
        }
    }
}

/// The battery as the Wii's Home Menu shows it, 0 to 4 bars, from the
/// driver's `capacity`.
///
/// `capacity` is the remote's raw battery byte as a percentage of 255, which
/// is not how full the batteries are: fresh ones read far below 100. The
/// conversion is Dolphin's linear fit to the Home Menu's bars
/// (`InputReportStatus::GetEstimatedCharge`, WiimoteReport.h).
pub fn battery_bars(capacity: u8) -> u8 {
    let charge = f64::from(capacity.min(100)) * 0.0246 - 0.013;
    (charge * 4.0).round().clamp(0.0, 4.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_remotes_own_parts_are_taken() {
        assert_eq!(Node::of("Nintendo Wii Remote"), Some(Node::Core));
        assert_eq!(Node::of("Nintendo Wii Remote\n"), Some(Node::Core));
        assert_eq!(Node::of("Nintendo Wii Remote IR"), Some(Node::Ir));
        assert_eq!(
            Node::of("Nintendo Wii Remote Accelerometer"),
            Some(Node::Accel)
        );
        assert_eq!(
            Node::of("Nintendo Wii Remote Motion Plus"),
            Some(Node::MotionPlus)
        );
        assert_eq!(Node::of("Nintendo Wii Remote Nunchuk"), Some(Node::Nunchuk));
        assert_eq!(
            Node::of("Nintendo Wii Remote Classic Controller"),
            Some(Node::Classic)
        );
        // Left to the generic controller path.
        for other in [
            "Nintendo Wii Remote Pro Controller",
            "Nintendo Wii Remote Balance Board",
            "Nintendo Wii Remote Guitar",
            "Nintendo Wii Remote Drums",
            "Nintendo Wii Remote Turntable",
            "Nintendo Switch Pro Controller",
            "CatosTV Wii keys",
            "",
        ] {
            assert_eq!(Node::of(other), None, "{other}");
        }
    }

    #[test]
    fn bluetooth_names() {
        assert!(is_remote_name("Nintendo RVL-CNT-01"));
        assert!(is_remote_name("Nintendo RVL-CNT-01-TR"));
        assert!(!is_remote_name("Nintendo RVL-CNT-01-UC"));
        assert!(!is_remote_name("Nintendo RVL-WBC-01"));
        assert!(!is_remote_name("Pro Controller"));
        assert_eq!(
            Kind::of("Nintendo RVL-CNT-01-UC").map(Kind::label),
            Some("Wii U Pro Controller")
        );
    }

    #[test]
    fn hid_identity() {
        let plus = parse_hid_uevent(
            "DRIVER=wiimote\nHID_ID=0005:0000057E:00000330\nHID_NAME=Nintendo RVL-CNT-01-TR\nHID_PHYS=aa\nHID_UNIQ=E0:E7:51:00:11:22\n",
        )
        .unwrap();
        assert_eq!(plus.kind, Kind::RemotePlus);
        assert_eq!(plus.address, "e0:e7:51:00:11:22");
        // A name BlueZ has not learned yet: the product id decides.
        let nameless = parse_hid_uevent("HID_ID=0005:0000057E:00000306\nHID_NAME=\n").unwrap();
        assert_eq!(nameless.kind, Kind::Remote);
        // Someone else's device, and rubbish.
        assert_eq!(
            parse_hid_uevent("HID_ID=0005:0000045E:0000028E\nHID_NAME=Nintendo RVL-CNT-01\n"),
            None
        );
        assert_eq!(parse_hid_uevent(""), None);
        assert_eq!(parse_hid_uevent("HID_ID=zz"), None);
    }

    #[test]
    fn battery_is_bars_not_a_percentage() {
        // What the kernel reports for fresh batteries (raw 0xC8 → 78) and for
        // a remote that still shows full on the Wii (raw 0x60 → 37).
        assert_eq!(battery_bars(78), 4);
        assert_eq!(battery_bars(37), 4);
        assert_eq!(battery_bars(30), 3);
        assert_eq!(battery_bars(23), 2);
        assert_eq!(battery_bars(10), 1);
        assert_eq!(battery_bars(1), 0);
        assert_eq!(battery_bars(0), 0);
        assert_eq!(battery_bars(255), 4);
    }

    #[test]
    fn extensions_the_driver_names() {
        assert_eq!(Extension::parse("none\n"), Extension::None);
        assert_eq!(Extension::parse("nunchuk\n"), Extension::Nunchuk);
        assert_eq!(Extension::parse("classic\n"), Extension::Classic);
        assert_eq!(Extension::parse("turntable\n"), Extension::Other);
        for e in [
            Extension::None,
            Extension::Nunchuk,
            Extension::Classic,
            Extension::Other,
        ] {
            assert_eq!(Extension::parse(e.key()), e);
        }
    }
}
