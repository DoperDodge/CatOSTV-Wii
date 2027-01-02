//! Graphics: which drivers a new install gets.
//!
//! The live USB's boot menu passes `catostv.gpu=auto|nvidia|open|safe`
//! (iso-overlay/grub/grub.cfg). The installer reads it from the kernel
//! command line and shows it on its summary; the install plan picks the
//! driver packages from it.

use std::path::Path;

/// What the boot menu asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpuChoice {
    /// Detect the graphics card(s) and choose.
    #[default]
    Auto,
    /// NVIDIA's own driver (`nvidia-open`).
    Nvidia,
    /// Open-source drivers only (Mesa; nouveau on NVIDIA).
    Open,
    /// No hardware acceleration: basic display, software rendering.
    Safe,
}

impl GpuChoice {
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Nvidia,
            Self::Nvidia => Self::Open,
            Self::Open => Self::Safe,
            Self::Safe => Self::Auto,
        }
    }

    /// From a kernel command line (`/proc/cmdline`); `Auto` when absent or
    /// unknown.
    pub fn from_cmdline(cmdline: &str) -> Self {
        cmdline
            .split_whitespace()
            .find_map(|w| w.strip_prefix("catostv.gpu="))
            .map(|v| match v {
                "nvidia" => Self::Nvidia,
                "open" => Self::Open,
                "safe" => Self::Safe,
                _ => Self::Auto,
            })
            .unwrap_or_default()
    }

    /// The running system's choice.
    pub fn current() -> Self {
        Self::from_cmdline(&std::fs::read_to_string("/proc/cmdline").unwrap_or_default())
    }

    /// For the installer's summary: "Graphics: …".
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Graphics: detected automatically",
            Self::Nvidia => "Graphics: NVIDIA driver",
            Self::Open => "Graphics: open drivers",
            Self::Safe => "Graphics: safe mode (no acceleration)",
        }
    }
}

/// A graphics card from `lspci -mm -nn`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    /// PCI address, "00:02.0".
    pub slot: String,
    pub vendor: Vendor,
    pub device_id: u16,
    /// "CometLake-S GT2 [UHD Graphics 630]".
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vendor {
    Intel,
    Amd,
    Nvidia,
    Other,
}

/// The `[xxxx]` id at the end of an `lspci -mm -nn` field.
fn bracket_id(field: &str) -> Option<u16> {
    let start = field.rfind('[')?;
    u16::from_str_radix(field[start + 1..].trim_end_matches(']'), 16).ok()
}

/// Display controllers (classes 0300 VGA, 0302 3D, 0380 display) from
/// `lspci -mm -nn`.
pub fn parse_lspci(text: &str) -> Vec<Gpu> {
    text.lines()
        .filter_map(|l| {
            let (slot, rest) = l.split_once(' ')?;
            let f: Vec<&str> = rest.split('"').skip(1).step_by(2).collect();
            let class = bracket_id(f.first()?)?;
            if !matches!(class, 0x0300 | 0x0302 | 0x0380) {
                return None;
            }
            let vendor = match bracket_id(f.get(1)?)? {
                0x8086 => Vendor::Intel,
                0x1002 | 0x1022 => Vendor::Amd,
                0x10de => Vendor::Nvidia,
                _ => Vendor::Other,
            };
            let dev = f.get(2)?;
            let name = dev.rfind(" [").map_or(*dev, |i| &dev[..i]).to_string();
            Some(Gpu {
                slot: slot.to_string(),
                vendor,
                device_id: bracket_id(dev)?,
                name,
            })
        })
        .collect()
}

/// The graphics cards of this machine (`lspci`, package pciutils).
pub fn detect(r: &mut dyn crate::process::Runner) -> Vec<Gpu> {
    r.run_ok(&crate::process::Cmd::new("lspci").args(["-mm", "-nn"]))
        .map(|o| parse_lspci(&o.stdout))
        .unwrap_or_default()
}

/// NVIDIA's open kernel modules (`nvidia-open`) need Turing (GTX 16 /
/// RTX 20) or newer; Turing's device ids start at 0x1e00.
pub fn nvidia_open_supported(device_id: u16) -> bool {
    device_id >= 0x1e00
}

/// Intel's graphics up to generation 9 (the HD and UHD Graphics of processors up
/// to 2020), by the first half of their device ids. None will be added to these.
const OLD_INTEL: [u8; 29] = [
    0x00, 0x01, 0x04, 0x08, 0x0a, 0x0b, 0x0c, 0x0d, 0x0f, 0x16, 0x19, 0x22, 0x25, 0x27, 0x29, 0x2a,
    0x2e, 0x31, 0x35, 0x3e, 0x41, 0x59, 0x5a, 0x71, 0x81, 0x87, 0x9b, 0xa0, 0x11,
];

/// Too slow for a 4K picture 60 times a second.
fn is_weak(vendor: u16, device: u16) -> bool {
    vendor == 0x8086 && OLD_INTEL.contains(&((device >> 8) as u8))
}

/// The same of the card CatosTV draws on (`/sys/class/drm`). With several it is
/// the one the firmware started on, see `catostv-session`.
pub fn draws_weakly(drm: &Path) -> bool {
    let id = |card: &Path, name: &str| {
        let text = std::fs::read_to_string(card.join("device").join(name)).ok()?;
        u16::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
    };
    let mut cards: Vec<_> = (0..10).map(|n| drm.join(format!("card{n}"))).collect();
    cards.retain(|c| id(c, "vendor").is_some());
    let first = cards.iter().find(|c| id(c, "boot_vga") == Some(1));
    first
        .or(cards.first())
        .is_some_and(|c| is_weak(id(c, "vendor").unwrap_or(0), id(c, "device").unwrap_or(0)))
}

/// What a new install gets for graphics.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DriverPlan {
    /// Packages on top of the base Mesa / Intel / AMD ones.
    pub packages: Vec<&'static str>,
    pub kernel_params: Vec<&'static str>,
    /// Android draws in software (its fast path needs Mesa on Intel/AMD).
    pub android_software: bool,
    /// The TV interface draws in software too (safe graphics).
    pub safe: bool,
    /// For the installer's summary: "Graphics: …".
    pub summary: String,
}

/// Drivers for `choice` on these cards.
pub fn plan(choice: GpuChoice, gpus: &[Gpu]) -> DriverPlan {
    let nvidia: Vec<&Gpu> = gpus.iter().filter(|g| g.vendor == Vendor::Nvidia).collect();
    let modern_nvidia = nvidia.iter().any(|g| nvidia_open_supported(g.device_id));
    let mesa_summary = || {
        let names: Vec<&str> = gpus
            .iter()
            .filter_map(|g| match g.vendor {
                Vendor::Intel => Some("Intel"),
                Vendor::Amd => Some("AMD"),
                _ => None,
            })
            .collect();
        if names.is_empty() {
            "Graphics: open drivers".to_string()
        } else {
            format!("Graphics: {} (open drivers)", names.join(" + "))
        }
    };
    let nouveau = |why: &str| DriverPlan {
        packages: vec!["vulkan-nouveau"],
        android_software: true,
        summary: format!("Graphics: NVIDIA, open drivers{why}"),
        ..Default::default()
    };
    match choice {
        GpuChoice::Safe => DriverPlan {
            kernel_params: vec!["nomodeset"],
            android_software: true,
            safe: true,
            summary: "Graphics: safe mode (no acceleration)".into(),
            ..Default::default()
        },
        GpuChoice::Nvidia | GpuChoice::Auto if modern_nvidia => DriverPlan {
            packages: vec!["nvidia-open", "nvidia-utils", "libva-nvidia-driver"],
            kernel_params: vec![
                "module_blacklist=nouveau",
                "nouveau.modeset=0",
                "nvidia_drm.modeset=1",
                "nvidia_drm.fbdev=1",
            ],
            android_software: true,
            summary: "Graphics: NVIDIA driver".into(),
            ..Default::default()
        },
        GpuChoice::Nvidia if !nvidia.is_empty() => {
            nouveau(" (this card is too old for NVIDIA's current driver)")
        }
        GpuChoice::Nvidia => DriverPlan {
            summary: format!("{}. No NVIDIA card found", mesa_summary()),
            ..Default::default()
        },
        _ if !nvidia.is_empty() && gpus.iter().all(|g| g.vendor == Vendor::Nvidia) => nouveau(""),
        _ => DriverPlan {
            summary: mesa_summary(),
            ..Default::default()
        },
    }
}

/// `/etc/catostv/gpu.conf` for the TV session (`catostv-session`).
pub fn gpu_conf(plan: &DriverPlan) -> String {
    format!(
        "# Written by the CatosTV installer.\nmode={}\n",
        if plan.safe { "safe" } else { "accelerated" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

    /// How a session's script starts labwc, which fails at once `fails` times and
    /// then runs: the renderer it is told to use, per start.
    fn starts(script: &str, fails: usize) -> (Vec<String>, TempDir) {
        let t = TempDir::new("session");
        // The stand-in ends the script with itself when it is done.
        let labwc = format!(
            "#!/bin/bash\necho \"${{WLR_RENDERER:-gpu}}${{LIBGL_ALWAYS_SOFTWARE:-}}\" >>'{0}/starts'\n\
             [[ $(wc -l <'{0}/starts') -gt {fails} ]] && kill $PPID\nexit 1\n",
            t.path().display()
        );
        for (name, text) in [("labwc", labwc.as_str()), ("sleep", "#!/bin/bash\n")] {
            let path = t.write(&format!("bin/{name}"), text);
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::var("PATH").unwrap();
        let mut cmd = std::process::Command::new("timeout");
        cmd.args(["20", "bash", &format!("{REPO}/{script}")])
            .env("PATH", format!("{}/bin:{path}", t.path().display()))
            .env("HOME", t.path())
            .env("XDG_RUNTIME_DIR", t.path())
            .env_remove("XDG_STATE_HOME")
            .env_remove("WLR_RENDERER")
            .env_remove("LIBGL_ALWAYS_SOFTWARE");
        cmd.output().unwrap();
        let starts = std::fs::read_to_string(t.path().join("starts")).unwrap();
        (starts.lines().map(str::to_string).collect(), t)
    }

    #[test]
    fn a_picture_comes_without_the_graphics_chip_if_need_be() {
        for script in [
            "target-root/usr/local/bin/catostv-session",
            "iso-overlay/usr-local-bin-catostv-live-session",
        ] {
            let (few, t) = starts(script, 2);
            assert_eq!(few, ["gpu"; 3], "{script}");
            let mark = |t: &TempDir| t.path().join("catostv-basic-graphics").exists();
            assert!(!mark(&t));
            let (many, t) = starts(script, 5);
            assert_eq!(
                many,
                ["gpu", "gpu", "gpu", "pixman1", "pixman1", "pixman1"],
                "{script}"
            );
            assert_eq!(mark(&t), script.starts_with("target"));
        }
    }

    /// What `catostv-live-gpu` decides for these cards: (vendor, device, the one
    /// the firmware started on).
    fn live(cmdline: &str, cards: &[(&str, &str, bool)]) -> Option<String> {
        let t = TempDir::new("live-gpu");
        t.write("proc/cmdline", cmdline);
        for (n, (vendor, device, first)) in cards.iter().enumerate() {
            let dir = format!("sys/bus/pci/devices/0000:0{n}:00.0");
            t.write(&format!("{dir}/class"), "0x030000\n");
            t.write(&format!("{dir}/vendor"), &format!("{vendor}\n"));
            t.write(&format!("{dir}/device"), &format!("{device}\n"));
            t.write(
                &format!("{dir}/boot_vga"),
                &format!("{}\n", u8::from(*first)),
            );
            // Its sound, and a disk.
            t.write(
                &format!("sys/bus/pci/devices/0000:0{n}:00.1/class"),
                "0x040300\n",
            );
        }
        let out = std::process::Command::new("bash")
            .arg(format!("{REPO}/iso-overlay/usr-local-bin-catostv-live-gpu"))
            .arg(t.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        std::fs::read_to_string(t.path().join("run/modprobe.d/catostv-gpu.conf")).ok()
    }

    #[test]
    fn the_stick_takes_nvidias_driver_for_the_cards_it_is_for() {
        let auto = "archisobasedir=arch quiet catostv.gpu=auto i915.enable_psr=0";
        let chosen = |cards: &[(&str, &str, bool)]| live(auto, cards).is_some();
        // RTX 3070 Ti; GTX 1660.
        assert!(chosen(&[("0x10de", "0x2482", true)]));
        assert!(chosen(&[("0x10de", "0x2184", true)]));
        assert!(!chosen(&[("0x10de", "0x1b81", true)]), "GTX 1070");
        assert!(!chosen(&[("0x1002", "0x73bf", true)]), "Radeon");
        // A laptop's second card, or a card beside the one with the picture.
        let intel = |first| ("0x8086", "0x9bc5", first);
        assert!(!chosen(&[intel(true), ("0x10de", "0x2482", false)]));
        assert!(chosen(&[intel(false), ("0x10de", "0x2482", true)]));
        assert!(!chosen(&[]));
        let wins = live(auto, &[("0x10de", "0x2482", true)]).unwrap();
        assert!(wins.contains("\nblacklist nouveau\n") && !wins.contains("blacklist nvidia"));
        // The other entries of the boot menu say what they want.
        for other in ["catostv.gpu=open", "catostv.gpu=safe nomodeset", "quiet"] {
            assert_eq!(live(other, &[("0x10de", "0x2482", true)]), None, "{other}");
        }
        // The plain entries leave the choice, and the same number decides here.
        let grub = include_str!("../../../iso-overlay/grub/grub.cfg");
        let entries = grub.lines().filter(|l| l.contains("linux $catostv_linux"));
        for line in entries {
            let auto = line.contains("catostv.gpu=auto");
            assert_eq!(!line.contains("module_blacklist="), auto, "{line}");
        }
        let script = include_str!("../../../iso-overlay/usr-local-bin-catostv-live-gpu");
        assert!(script.contains(">= 0x1e00") && nvidia_open_supported(0x1e00));
        assert!(!nvidia_open_supported(0x1dff));
    }

    #[test]
    fn old_intel_graphics_are_weak() {
        // HD 4400, 520, 530, 630, UHD 605, 620, 630; N3xxx, N4xxx.
        for old in [
            0x0a16, 0x1916, 0x1912, 0x5912, 0x3184, 0x5917, 0x9bc5, 0x22b1, 0x3e92,
        ] {
            assert!(is_weak(0x8086, old), "{old:04x}");
        }
        // Iris Plus (Ice Lake), Xe (Tiger Lake), N100, Arc A380 and B580, UHD 770.
        for new in [0x8a52, 0x9a49, 0x46d1, 0x56a5, 0xe20b, 0x4680] {
            assert!(!is_weak(0x8086, new), "{new:04x}");
        }
        // A GeForce RTX 2070 and a Radeon have such numbers as well.
        assert!(!is_weak(0x10de, 0x1916) && !is_weak(0x1002, 0x1636));
    }

    #[test]
    fn the_card_that_draws_counts() {
        let dir = crate::testutil::TempDir::new("weak");
        let card = |n: u8, vendor: &str, device: &str, boots: &str| {
            let at = dir.path().join(format!("card{n}/device"));
            std::fs::create_dir_all(&at).unwrap();
            for (name, text) in [("vendor", vendor), ("device", device), ("boot_vga", boots)] {
                std::fs::write(at.join(name), format!("{text}\n")).unwrap();
            }
        };
        assert!(!draws_weakly(dir.path()));
        card(1, "0x8086", "0x1916", "1");
        assert!(draws_weakly(dir.path()));
        card(0, "0x10de", "0x2482", "0");
        assert!(draws_weakly(dir.path()));
        card(1, "0x8086", "0x1916", "0");
        card(0, "0x10de", "0x2482", "1");
        assert!(!draws_weakly(dir.path()));
    }

    // Real `lspci -mm -nn` lines (the TV, a server, made-up NVIDIA ones).
    const INTEL: &str = r#"00:02.0 "VGA compatible controller [0300]" "Intel Corporation [8086]" "CometLake-S GT2 [UHD Graphics 630] [9bc5]" -r05 -p00 "Dell [1028]" "Device [0b8a]""#;
    const ASPEED: &str = r#"09:00.0 "VGA compatible controller [0300]" "ASPEED Technology, Inc. [1a03]" "ASPEED Graphics Family [2000]" -r21 -p00 "ASPEED Technology, Inc. [1a03]" "ASPEED Graphics Family [2000]""#;
    const RTX: &str = r#"01:00.0 "VGA compatible controller [0300]" "NVIDIA Corporation [10de]" "AD106 [GeForce RTX 4060 Ti] [2803]" -ra1 -p00 "Device [1462]" "Device [5170]""#;
    const GTX970: &str = r#"01:00.0 "VGA compatible controller [0300]" "NVIDIA Corporation [10de]" "GM204 [GeForce GTX 970] [13c2]" -ra1 -p00 "Device [1462]" "Device [3160]""#;
    const AUDIO: &str = r#"00:1f.3 "Audio device [0403]" "Intel Corporation [8086]" "Comet Lake PCH cAVS [06c8]" -r00 -p00 "Dell [1028]" "Device [0b8a]""#;

    #[test]
    fn lspci_parsing() {
        let g = parse_lspci(&format!("{INTEL}\n{AUDIO}\n{RTX}\n"));
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].vendor, Vendor::Intel);
        assert_eq!(g[0].device_id, 0x9bc5);
        assert_eq!(g[0].name, "CometLake-S GT2 [UHD Graphics 630]");
        assert_eq!(g[1].vendor, Vendor::Nvidia);
        assert_eq!(parse_lspci(ASPEED)[0].vendor, Vendor::Other);
    }

    #[test]
    fn driver_plans() {
        let intel = parse_lspci(INTEL);
        let p = plan(GpuChoice::Auto, &intel);
        assert!(p.packages.is_empty() && !p.android_software);
        assert_eq!(p.summary, "Graphics: Intel (open drivers)");
        // A current NVIDIA card next to the Intel one: NVIDIA's driver.
        let both = parse_lspci(&format!("{INTEL}\n{RTX}"));
        let p = plan(GpuChoice::Auto, &both);
        assert_eq!(
            p.packages,
            ["nvidia-open", "nvidia-utils", "libva-nvidia-driver"]
        );
        assert!(p.kernel_params.contains(&"nvidia_drm.modeset=1"));
        assert!(p.kernel_params.contains(&"nouveau.modeset=0"));
        assert!(
            !plan(GpuChoice::Open, &both)
                .kernel_params
                .contains(&"nouveau.modeset=0")
        );
        assert!(p.android_software);
        // "Open drivers" keeps Mesa, also with that card.
        assert!(plan(GpuChoice::Open, &both).packages.is_empty());
        // Too old for nvidia-open: nouveau, Android in software.
        let old = parse_lspci(GTX970);
        let p = plan(GpuChoice::Nvidia, &old);
        assert_eq!(p.packages, ["vulkan-nouveau"]);
        assert!(p.summary.contains("too old"));
        assert_eq!(plan(GpuChoice::Auto, &old).packages, ["vulkan-nouveau"]);
        // Safe graphics.
        let p = plan(GpuChoice::Safe, &both);
        assert!(p.safe && p.kernel_params == ["nomodeset"] && p.packages.is_empty());
        assert!(gpu_conf(&p).contains("mode=safe"));
    }

    #[test]
    fn choice_from_the_kernel_command_line() {
        let base = "archisobasedir=arch quiet";
        assert_eq!(GpuChoice::from_cmdline(base), GpuChoice::Auto);
        assert_eq!(
            GpuChoice::from_cmdline(&format!("{base} catostv.gpu=nvidia")),
            GpuChoice::Nvidia
        );
        assert_eq!(
            GpuChoice::from_cmdline("catostv.gpu=open x"),
            GpuChoice::Open
        );
        assert_eq!(
            GpuChoice::from_cmdline("catostv.gpu=safe nomodeset"),
            GpuChoice::Safe
        );
        assert_eq!(
            GpuChoice::from_cmdline("catostv.gpu=weird"),
            GpuChoice::Auto
        );
    }
}
