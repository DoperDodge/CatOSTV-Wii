//! What the programs that run use, for Recents and the page "Running
//! programs": CPU and memory. Which processes belong together says
//! [`crate::programs`].
//!
//! CPU is a share of the whole machine between two samples, like a task
//! manager's.

use crate::programs::{Known, Part, processes};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// What one of them uses.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AppUsage {
    /// Percent of the whole machine (all cores) since the last sample.
    pub cpu: f32,
    /// Memory of its own in bytes, as task managers count it: without files
    /// and what it shares.
    pub memory: u64,
}

/// The whole system and everything in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub parts: BTreeMap<Part, AppUsage>,
    /// Percent of the whole machine in use.
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
}

impl Usage {
    /// CatosTV and the system: what the others leave.
    pub fn system(&self) -> AppUsage {
        let parts = || self.parts.values();
        AppUsage {
            cpu: (self.cpu - parts().map(|u| u.cpu).sum::<f32>()).max(0.0),
            memory: self
                .mem_used
                .saturating_sub(parts().map(|u| u.memory).sum()),
        }
    }
}

/// Total and idle ticks from the `cpu` line of `/proc/stat`.
pub fn parse_cpu_total(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|x| x.parse().ok())
        .collect();
    let total: u64 = v.iter().take(8).sum();
    // idle + iowait
    let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
    Some((total, idle))
}

/// (used, total) bytes from `/proc/meminfo` (used = total − available).
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let kb = |key: &str| -> Option<u64> {
        let l = text.lines().find(|l| l.starts_with(key))?;
        l.split_whitespace().nth(1)?.parse().ok()
    };
    let total = kb("MemTotal:")? * 1024;
    let avail = kb("MemAvailable:")? * 1024;
    Some((total.saturating_sub(avail), total))
}

/// What all of Android has for itself (`memory.stat` of its control group).
/// Its processes start as copies of one, and each counts what they share.
fn android(groups: &Path) -> Option<u64> {
    let dir = std::fs::read_dir(groups).ok()?.flatten();
    let its = dir.filter(|d| {
        let name = d.file_name();
        name.to_string_lossy().starts_with("lxc.payload.waydroid")
    });
    let stats = its.filter_map(|d| std::fs::read_to_string(d.path().join("memory.stat")).ok());
    let bytes = |stat: String| {
        let own = stat.lines().filter_map(|l| l.split_once(' '));
        let own = own.filter(|(key, _)| ["anon", "shmem", "kernel"].contains(key));
        own.filter_map(|(_, n)| n.parse::<u64>().ok()).sum::<u64>()
    };
    stats.map(bytes).reduce(|a, b| a + b)
}

/// Share of `delta_total` machine ticks that `delta_app` used, in percent.
pub fn percent(delta_app: u64, delta_total: u64) -> f32 {
    if delta_total == 0 {
        return 0.0;
    }
    (delta_app as f32 / delta_total as f32 * 100.0).clamp(0.0, 100.0)
}

/// Keeps the previous sample so CPU can be computed from the difference.
#[derive(Debug, Default)]
pub struct Sampler {
    /// pid → (what it belongs to, ticks) at the last sample.
    prev: HashMap<u32, (Part, u64)>,
    prev_cpu: Option<(u64, u64)>,
}

impl Sampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read `/proc` once. The first call reports 0 % CPU (no previous
    /// sample); memory is right from the start.
    pub fn sample(&mut self, known: &Known) -> Usage {
        self.sample_in(Path::new("/proc"), Path::new("/sys/fs/cgroup"), known)
    }

    fn sample_in(&mut self, proc: &Path, groups: &Path, known: &Known) -> Usage {
        let mut usage = Usage::default();
        let text = |file: &str| std::fs::read_to_string(proc.join(file)).ok();
        let cpu = text("stat").and_then(|s| parse_cpu_total(&s));
        if let Some((used, total)) = text("meminfo").and_then(|s| parse_meminfo(&s)) {
            (usage.mem_used, usage.mem_total) = (used, total);
        }
        let mut passed = 0;
        if let (Some((t, i)), Some((pt, pi))) = (cpu, self.prev_cpu) {
            passed = t.saturating_sub(pt);
            usage.cpu = percent(passed.saturating_sub(i.saturating_sub(pi)), passed);
        }
        let mut now = HashMap::new();
        let mut ticks: HashMap<Part, u64> = HashMap::new();
        for p in processes(proc, known) {
            usage.parts.entry(p.part.clone()).or_default().memory += p.memory;
            // Only time spent since the last sample; a new process counts
            // from now.
            let before = self.prev.get(&p.pid).filter(|(part, _)| *part == p.part);
            let before = before.map_or(p.ticks, |(_, t)| *t);
            *ticks.entry(p.part.clone()).or_default() += p.ticks.saturating_sub(before);
            now.insert(p.pid, (p.part, p.ticks));
        }
        for (part, ticks) in ticks {
            usage.parts.entry(part).or_default().cpu = percent(ticks, passed);
        }
        if usage.parts.contains_key(&Part::Android)
            && let Some(all) = android(groups)
        {
            let apps = known.packages.iter().map(|(id, _)| Part::App(id.clone()));
            let apps = apps
                .filter_map(|app| usage.parts.get(&app))
                .map(|u| u.memory);
            let rest = all.saturating_sub(apps.sum());
            usage.parts.entry(Part::Android).or_default().memory = rest;
        }
        self.prev = now;
        self.prev_cpu = cpu;
        usage
    }
}

/// "840 MB", "1.2 GB", short, for a TV.
pub fn bytes_short(b: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let mb = b as f64 / MB;
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{} MB", mb.round() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn meminfo_and_cpu_lines() {
        let mi = "MemTotal:       16000000 kB\nMemFree: 1 kB\nMemAvailable:   10000000 kB\n";
        assert_eq!(
            parse_meminfo(mi),
            Some((6_000_000 * 1024, 16_000_000 * 1024))
        );
        let st = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 2 3\n";
        assert_eq!(parse_cpu_total(st), Some((1000, 850)));
    }

    #[test]
    fn percent_and_sizes() {
        assert_eq!(percent(50, 200), 25.0);
        assert_eq!(percent(5, 0), 0.0);
        assert_eq!(percent(500, 200), 100.0);
        assert_eq!(bytes_short(840 * 1024 * 1024), "840 MB");
        assert_eq!(bytes_short(1229 * 1024 * 1024), "1.2 GB");
    }

    #[test]
    fn sampler_reads_a_fake_proc() {
        let dir = TempDir::new("usage");
        let write = |file: &str, text: &str| std::fs::write(dir.path().join(file), text).unwrap();
        std::fs::create_dir_all(dir.path().join("42")).unwrap();
        write("stat", "cpu  100 0 0 900 0 0 0 0\n");
        write("meminfo", "MemTotal: 1000 kB\nMemAvailable: 400 kB\n");
        write("42/environ", "CATOSTV_APP_ID=kodi\0");
        write("42/stat", "42 (kodi) S 1 1 0 0 -1 0 0 0 0 0 10 0 0");
        write("42/statm", "100 30 5");
        let mut s = Sampler::new();
        let kodi = Part::App("kodi".into());
        let nothing = Path::new("/nothing");
        let first = s.sample_in(dir.path(), nothing, &Known::default());
        let (cpu, memory) = (0.0, 25 * 4096);
        assert_eq!(first.parts[&kodi], AppUsage { cpu, memory });
        assert_eq!((first.mem_used, first.mem_total), (600 * 1024, 1000 * 1024));
        // 100 more machine ticks: 30 of them kodi's, 20 somebody else's.
        write("stat", "cpu  150 0 0 950 0 0 0 0\n");
        write("42/stat", "42 (kodi) S 1 1 0 0 -1 0 0 0 0 0 40 0 0");
        let second = s.sample_in(dir.path(), nothing, &Known::default());
        assert_eq!((second.cpu, second.parts[&kodi].cpu.round()), (50.0, 30.0));
        let rest = second.system();
        assert_eq!((rest.cpu.round(), rest.memory), (20.0, 500 * 1024));
    }

    #[test]
    fn what_androids_programs_share_counts_once() {
        let dir = TempDir::new("usage-android");
        let write = |file: &str, text: &str| {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        // They all start as copies of one, and say so much each.
        for (pid, name) in [(80, "zygote"), (81, "system_server"), (82, "org.smarttube")] {
            write(
                &format!("proc/{pid}/stat"),
                &format!("{pid} ({name}) S 1 1 0 0 -1 0 0 0 0 0 1 0 0"),
            );
            write(&format!("proc/{pid}/statm"), "9000 5120 2560");
            write(&format!("proc/{pid}/cmdline"), name);
            write(&format!("proc/{pid}/cgroup"), "0::/lxc.payload.waydroid\n");
        }
        let known = Known {
            packages: vec![("tube".into(), "org.smarttube".into())],
            own: vec![],
        };
        let android = |groups: &str| {
            let usage = Sampler::new().sample_in(
                &dir.path().join("proc"),
                &dir.path().join(groups),
                &known,
            );
            let of = |part: &Part| usage.parts[part].memory >> 20;
            (of(&Part::App("tube".into())), of(&Part::Android))
        };
        assert_eq!(android("nothing"), (10, 20));
        // All of it together has 15 MB, files that can be read again aside.
        let mb = |n: u64| n << 20;
        let stat = format!(
            "anon {}\nfile {}\nkernel {}\nshmem {}\n",
            mb(12),
            mb(900),
            mb(2),
            mb(1)
        );
        write("groups/lxc.payload.waydroid/memory.stat", &stat);
        write("groups/user.slice/memory.stat", &stat);
        assert_eq!(android("groups"), (10, 5));
        // What one app says can be more than all of it.
        write("few/lxc.payload.waydroid/memory.stat", "anon 1000\n");
        assert_eq!(android("few"), (10, 0));
    }
}
