//! The performance display (Settings → Debug): what the processor, the
//! graphics chip, the disk and the memory do, and with whom, in a small table
//! over every app. `catostv-overlay` draws it. Made to be photographed when
//! something is slow on a TV nobody else can look into.

use crate::i18n::tr;
use crate::ui::running::name;
use catostv_core::display;
use catostv_core::hands::{self, News, Sheet};
use catostv_core::process::SystemRunner;
use catostv_core::running::{self, Program, Running};
use catostv_core::settings::{AppView, SystemSnapshot};
use catostv_core::usage::{self, Sampler, Usage};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(2);
/// Programs in the table.
const MOST: usize = 4;

/// What it has to know of CatosTV: the names of what runs, and the TV.
#[derive(Clone, Default)]
pub struct Scene {
    pub running: Running,
    pub home: Vec<AppView>,
    pub sys: SystemSnapshot,
    pub display: String,
}

/// It is there as long as this is.
pub struct Meter(Arc<Mutex<Scene>>);

impl Meter {
    pub fn start(scene: Scene) -> Self {
        let scene = Arc::new(Mutex::new(scene));
        let its = Arc::downgrade(&scene);
        std::thread::spawn(move || measure(&its));
        Self(scene)
    }

    pub fn see(&self, scene: Scene) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = scene;
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        let _ = hands::tell(&News::Sheet(None));
    }
}

fn measure(scene: &Weak<Mutex<Scene>>) {
    let mut sampler = Sampler::new();
    loop {
        let Some(now) = scene.upgrade() else { return };
        let now = now.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let usage = sampler.sample(&running::known(&now.running.cards, &now.home));
        let running = Running {
            usage,
            cards: now.running.cards,
        };
        let programs = running::list(&running, &now.home, &now.sys);
        let displays = display::outputs(&mut SystemRunner).unwrap_or_default();
        let on = || displays.iter().filter(|o| o.enabled);
        let tv = on().find(|o| o.name == now.display).or_else(|| on().next());
        let mode = tv.and_then(|o| o.current_mode()).map(|m| m.label());
        let clock = usage::clock(Path::new("/sys/devices/system/cpu"));
        let sheet = Sheet {
            display: tv.map(|o| o.name.clone()).unwrap_or_default(),
            rows: rows(&programs, &running.usage, mode, clock),
        };
        // (Switched off meanwhile.)
        if scene.strong_count() == 0 {
            return;
        }
        let _ = hands::tell(&News::Sheet(Some(sheet)));
        std::thread::sleep(EVERY);
    }
}

fn rows(
    programs: &[Program],
    usage: &Usage,
    mode: Option<String>,
    clock: Option<f32>,
) -> Vec<Vec<String>> {
    let percent = |v: f32| format!("{v:.0} %");
    let drawing = |v: Option<f32>| v.map_or_else(|| "–".to_string(), percent);
    let mut rows = Vec::new();
    let clock = clock.map(|ghz| format!("{ghz:.1} GHz"));
    let first: Vec<String> = mode.into_iter().chain(clock).collect();
    if !first.is_empty() {
        rows.push(vec![first.join(" · ")]);
    }
    rows.push(vec![
        String::new(),
        tr("Processor"),
        tr("Graphics"),
        tr("Memory"),
    ]);
    let gb = |bytes: u64| format!("{:.1}", bytes as f64 / f64::from(1 << 30));
    rows.push(vec![
        tr("Everything"),
        percent(usage.cpu),
        drawing(usage.graphics),
        format!("{} / {} GB", gb(usage.mem_used), gb(usage.mem_total)),
    ]);
    // Those that do the most.
    let does = |p: &Program| p.uses.map(|u| u.cpu + u.graphics.unwrap_or(0.0));
    let mut busy: Vec<(&Program, f32)> = programs
        .iter()
        .filter_map(|p| Some((p, does(p)?)))
        .collect();
    busy.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (p, _) in busy.into_iter().take(MOST) {
        let Some(uses) = p.uses else { continue };
        rows.push(vec![
            name(p),
            percent(uses.cpu),
            drawing(uses.graphics),
            usage::bytes_short(uses.memory),
        ]);
    }
    if let Some([disk, memory]) = usage.waits {
        let words = tr("Waiting for the disk %1, for memory %2");
        let words = words.replace("%1", &percent(disk));
        rows.push(vec![words.replace("%2", &percent(memory))]);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use catostv_core::running::Kind;
    use catostv_core::usage::AppUsage;

    #[test]
    fn the_busiest_come_first() {
        let program = |name: &str, kind, cpu, graphics, mb: u64| Program {
            key: name.into(),
            kind,
            entry: None,
            name: name.into(),
            parts: vec![],
            uses: Some(AppUsage {
                cpu,
                memory: mb << 20,
                graphics,
            }),
        };
        let quiet = Program {
            uses: None,
            ..program("A second window", Kind::Background, 0.0, None, 0)
        };
        let programs = [
            program("Kodi", Kind::Background, 0.0, None, 90),
            quiet,
            program("Steam", Kind::Background, 62.4, Some(0.0), 1900),
            program("Android", Kind::Android, 8.0, None, 900),
            program(
                "CatosTV and the system",
                Kind::System,
                2.0,
                Some(12.0),
                1000,
            ),
            program("Firefox", Kind::Background, 1.0, Some(0.0), 300),
        ];
        let usage = Usage {
            cpu: 73.4,
            graphics: Some(12.0),
            mem_used: 51 << 27,
            mem_total: 77 << 27,
            waits: Some([12.3, 0.0]),
            ..Usage::default()
        };
        let rows = rows(
            &programs,
            &usage,
            Some("1920 × 1080 · 60 Hz".into()),
            Some(2.4),
        );
        let lines: Vec<String> = rows.iter().map(|row| row.join("|")).collect();
        let expected = [
            "1920 × 1080 · 60 Hz · 2.4 GHz",
            "|Processor|Graphics|Memory",
            "Everything|73 %|12 %|6.4 / 9.6 GB",
            "Steam|62 %|0 %|1.9 GB",
            "CatosTV and the system|2 %|12 %|1.0 GB",
            "Android|8 %|–|900 MB",
            "Firefox|1 %|0 %|300 MB",
            "Waiting for the disk 12 %, for memory 0 %",
        ];
        assert_eq!(lines, expected);
    }

    #[test]
    fn it_says_what_is_known() {
        let rows = rows(&[], &Usage::default(), None, None);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][1..], ["0 %", "–", "0.0 / 0.0 GB"]);
    }
}
