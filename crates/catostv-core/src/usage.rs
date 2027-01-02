//! What the programs that run use, for Recents, the page "Running programs"
//! and the performance display: CPU, memory and the graphics chip. Which
//! processes belong together says [`crate::programs`].
//!
//! CPU is a share of the whole machine between two samples, like a task
//! manager's.

use crate::programs::{Known, Part, processes};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::{Duration, Instant};

/// What one of them uses.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AppUsage {
    /// Percent of the whole machine (all cores) since the last sample.
    pub cpu: f32,
    /// Memory of its own in bytes, as task managers count it: without files
    /// and what it shares.
    pub memory: u64,
    /// Percent of the time since the last sample that the graphics chip has
    /// drawn for it. `None`: its driver doesn't say, or it doesn't draw.
    pub graphics: Option<f32>,
}

impl std::ops::AddAssign for AppUsage {
    fn add_assign(&mut self, other: Self) {
        self.cpu += other.cpu;
        self.memory += other.memory;
        self.graphics = [self.graphics, other.graphics]
            .into_iter()
            .flatten()
            .reduce(|a, b| a + b);
    }
}

/// The whole system and everything in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub parts: BTreeMap<Part, AppUsage>,
    /// Percent of the whole machine in use.
    pub cpu: f32,
    /// All that the graphics chip has drawn, as far as it is known.
    pub graphics: Option<f32>,
    pub mem_used: u64,
    pub mem_total: u64,
    /// Percent of the time in which some program had to wait for the disk,
    /// and for memory.
    pub waits: Option<[f32; 2]>,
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
            graphics: self.graphics.map(|all| {
                let theirs: f32 = parts().filter_map(|u| u.graphics).sum();
                (all - theirs).max(0.0)
            }),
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

/// The part of a graphics chip that draws, as its drivers call it: i915,
/// amdgpu, xe, and those of smaller ones.
const DRAWS: [&str; 6] = ["render", "gfx", "rcs", "3d", "gpu", "fragment"];

/// How long it has drawn for somebody.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drew {
    Nanoseconds(u64),
    /// Of its own clock, and how many there were.
    Cycles(u64, u64),
}

impl Drew {
    /// Percent of the time that has passed.
    fn since(self, before: Self, passed: Duration) -> f32 {
        let (drew, all) = match (self, before) {
            (Self::Nanoseconds(n), Self::Nanoseconds(b)) => {
                (n.saturating_sub(b), passed.as_nanos() as u64)
            }
            (Self::Cycles(n, all), Self::Cycles(b, before)) => {
                (n.saturating_sub(b), all.saturating_sub(before))
            }
            _ => (0, 0),
        };
        percent(drew, all)
    }
}

/// One connection to a graphics chip, and how long that has drawn for it
/// (`/proc/<pid>/fdinfo/<n>`, the kernel's drm-usage-stats).
fn parse_connection(text: &str) -> Option<(String, Drew)> {
    let field = |key: &str| {
        let value = |line: &str| {
            Some(
                line.strip_prefix(key)?
                    .strip_prefix(':')?
                    .trim()
                    .to_string(),
            )
        };
        text.lines().find_map(value)
    };
    let number = |key: &str| field(key)?.split_whitespace().next()?.parse().ok();
    let id = field("drm-client-id")?;
    let drew = DRAWS.iter().find_map(|part| {
        let time = number(&format!("drm-engine-{part}")).map(Drew::Nanoseconds);
        time.or_else(|| {
            let of = |what: &str| number(&format!("drm-{what}-{part}"));
            Some(Drew::Cycles(of("cycles")?, of("total-cycles")?))
        })
    })?;
    Some((
        format!("{} {id}", field("drm-pdev").unwrap_or_default()),
        drew,
    ))
}

/// All connections of a process. (Those of other accounts are their secret.)
fn connections(process: &Path) -> Vec<(String, Drew)> {
    let open = std::fs::read_dir(process.join("fd")).into_iter().flatten();
    let chip = |fd: &std::fs::DirEntry| {
        std::fs::read_link(fd.path()).is_ok_and(|to| to.starts_with("/dev/dri"))
    };
    let about = |fd: std::fs::DirEntry| process.join("fdinfo").join(fd.file_name());
    open.flatten()
        .filter(chip)
        .filter_map(|fd| parse_connection(&std::fs::read_to_string(about(fd)).ok()?))
        .collect()
}

/// For how long some program has had to wait, in microseconds
/// (`/proc/pressure/…`).
fn parse_waited(text: &str) -> Option<u64> {
    let some = text.lines().find(|l| l.starts_with("some "))?;
    some.split_once("total=")?.1.trim().parse().ok()
}

/// The highest clock of a processor right now, in GHz (`/sys/devices/system/cpu`).
pub fn clock(processors: &Path) -> Option<f32> {
    let each = std::fs::read_dir(processors).ok()?.flatten();
    let khz = |p: std::fs::DirEntry| {
        let file = p.path().join("cpufreq/scaling_cur_freq");
        std::fs::read_to_string(file)
            .ok()?
            .trim()
            .parse::<f32>()
            .ok()
    };
    each.filter_map(khz).reduce(f32::max).map(|khz| khz / 1e6)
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
    /// Connections to the graphics chip, waits for the disk and for memory,
    /// and when that was.
    drew: HashMap<String, Drew>,
    waited: Option<[u64; 2]>,
    at: Option<Instant>,
}

impl Sampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read `/proc` once. The first call reports 0 % CPU (no previous
    /// sample); memory is right from the start.
    pub fn sample(&mut self, known: &Known) -> Usage {
        let (proc, groups) = (Path::new("/proc"), Path::new("/sys/fs/cgroup"));
        let mut usage = self.sample_in(proc, groups, known);
        self.time(&mut usage, proc, Instant::now());
        usage
    }

    /// What is counted in time: drawing and waiting.
    fn time(&mut self, usage: &mut Usage, proc: &Path, now: Instant) {
        let passed = self
            .at
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        let mut drew: HashMap<String, (Drew, Option<Part>)> = HashMap::new();
        for entry in std::fs::read_dir(proc).into_iter().flatten().flatten() {
            let pid = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<u32>().ok());
            let Some(pid) = pid else { continue };
            let part = self.prev.get(&pid).map(|(part, _)| part);
            for (id, time) in connections(&entry.path()) {
                // One that several have counts once.
                let it = drew.entry(id).or_insert((time, None));
                it.1 = it.1.take().or_else(|| part.cloned());
            }
        }
        for (id, (time, part)) in &drew {
            let share = self
                .drew
                .get(id)
                .map_or(0.0, |before| time.since(*before, passed));
            *usage.graphics.get_or_insert(0.0) += share;
            if let Some(uses) = part.as_ref().and_then(|p| usage.parts.get_mut(p)) {
                *uses.graphics.get_or_insert(0.0) += share;
            }
        }
        let of = |what: &str| {
            let text = std::fs::read_to_string(proc.join("pressure").join(what)).ok()?;
            parse_waited(&text)
        };
        let waited = of("io")
            .zip(of("memory"))
            .map(|(disk, memory)| [disk, memory]);
        usage.waits = waited.map(|now| {
            let before = self.waited.unwrap_or(now);
            let share = |i: usize| now[i].saturating_sub(before[i]);
            [0, 1].map(|i| percent(share(i), passed.as_micros() as u64))
        });
        self.drew = drew.into_iter().map(|(id, (time, _))| (id, time)).collect();
        (self.waited, self.at) = (waited, Some(now));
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
        let memory = 25 * 4096;
        let uses = AppUsage {
            memory,
            ..AppUsage::default()
        };
        assert_eq!(first.parts[&kodi], uses);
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
    fn a_connection_says_how_long_the_chip_has_drawn_for_it() {
        // As i915 and amdgpu write it, and xe.
        let intel = "pos:\t0\nflags:\t0100002\ndrm-driver:\ti915\ndrm-pdev:\t0000:00:02.0\n\
            drm-client-id:\t7\ndrm-engine-render:\t9288864723 ns\ndrm-engine-copy:\t2035071108 ns\n\
            drm-engine-video:\t0 ns\ndrm-engine-capacity-video:\t2\n";
        let id = "0000:00:02.0 7".to_string();
        assert_eq!(
            parse_connection(intel),
            Some((id, Drew::Nanoseconds(9_288_864_723)))
        );
        let amd = "drm-driver:\tamdgpu\ndrm-client-id:\t12\ndrm-engine-gfx:\t55 ns\n";
        assert_eq!(
            parse_connection(amd),
            Some((" 12".into(), Drew::Nanoseconds(55)))
        );
        let xe =
            "drm-client-id:\t3\ndrm-cycles-rcs:\t28257900\ndrm-total-cycles-rcs:\t7655183225\n";
        let cycles = Drew::Cycles(28_257_900, 7_655_183_225);
        assert_eq!(parse_connection(xe), Some((" 3".into(), cycles)));
        // A driver that doesn't count, and something else altogether.
        assert_eq!(
            parse_connection("drm-driver:\tvirtio_gpu\ndrm-client-id:\t4\n"),
            None
        );
        assert_eq!(parse_connection("pos:\t0\nflags:\t02\n"), None);
        let second = Duration::from_secs(1);
        let ns = Drew::Nanoseconds;
        assert_eq!(ns(700_000_000).since(ns(200_000_000), second), 50.0);
        assert_eq!(
            Drew::Cycles(30, 300).since(Drew::Cycles(10, 200), second),
            20.0
        );
        assert_eq!(ns(5).since(Drew::Cycles(1, 2), second), 0.0);
    }

    #[test]
    fn what_the_graphics_chip_does_and_for_whom() {
        let dir = TempDir::new("usage-graphics");
        let proc = dir.path();
        let write = |file: &str, text: &str| {
            let path = proc.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let connect = |pid: u32, fd: u32, to: &str| {
            std::fs::create_dir_all(proc.join(format!("{pid}/fd"))).unwrap();
            std::os::unix::fs::symlink(to, proc.join(format!("{pid}/fd/{fd}"))).unwrap();
        };
        let drew = |pid: u32, fd: u32, client: u32, ms: u64| {
            let text = format!(
                "drm-client-id:\t{client}\ndrm-engine-render:\t{} ns\n",
                ms * 1_000_000
            );
            write(&format!("{pid}/fdinfo/{fd}"), &text);
        };
        for (pid, app) in [(42, "steam"), (43, "steam"), (44, "")] {
            write(
                &format!("{pid}/stat"),
                &format!("{pid} (x) S 1 1 0 0 -1 0 0 0 0 0 10 0 0"),
            );
            write(
                &format!("{pid}/environ"),
                &format!("CATOSTV_APP_ID={app}\0"),
            );
            connect(pid, 3, "/dev/dri/renderD128");
        }
        // Two of its processes have the same connection, a third has another.
        connect(43, 4, "/dev/dri/card0");
        connect(44, 5, "/tmp/other");
        let all = |steam: u64, more: u64, compositor: u64| {
            drew(42, 3, 1, steam);
            drew(43, 3, 1, steam);
            drew(43, 4, 2, more);
            drew(44, 3, 9, compositor);
        };
        write(
            "44/fdinfo/5",
            "drm-client-id:\t10\ndrm-engine-render:\t99 ns\n",
        );
        write(
            "pressure/io",
            "some avg10=0.00 avg60=0.00 avg300=0.00 total=1000000\nfull avg10=0 total=9\n",
        );
        write(
            "pressure/memory",
            "some avg10=0.00 avg60=0.00 avg300=0.00 total=5\nfull avg10=0 total=9\n",
        );
        let steam = Part::App("steam".into());
        let (mut s, start) = (Sampler::new(), Instant::now());
        let mut look = |secs: u64| {
            let mut usage = s.sample_in(proc, Path::new("/nothing"), &Known::default());
            s.time(&mut usage, proc, start + Duration::from_secs(secs));
            let whole = |v: Option<f32>| v.map(|v| v.round() as u32);
            let waits = usage.waits.map(|w| w.map(|w| w.round() as u32));
            (
                whole(usage.graphics),
                whole(usage.parts[&steam].graphics),
                waits,
                whole(usage.system().graphics),
            )
        };
        all(5000, 100, 300);
        // Nothing to compare with yet.
        assert_eq!(look(0), (Some(0), Some(0), Some([0, 0]), Some(0)));
        all(6000, 200, 500);
        write(
            "pressure/io",
            "some avg10=0.00 avg60=0.00 avg300=0.00 total=1500000\nfull avg10=0 total=9\n",
        );
        assert_eq!(look(2), (Some(65), Some(55), Some([25, 0]), Some(10)));
    }

    #[test]
    fn the_clock_is_that_of_the_fastest_processor() {
        let dir = TempDir::new("usage-clock");
        assert_eq!(clock(dir.path()), None);
        for (processor, khz) in [("cpu0", "800000"), ("cpu1", "2400000"), ("cpufreq", "9")] {
            let folder = dir.path().join(processor).join("cpufreq");
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("scaling_cur_freq"), format!("{khz}\n")).unwrap();
        }
        assert_eq!(clock(dir.path()), Some(2.4));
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
