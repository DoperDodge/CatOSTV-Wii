//! Settings → Updates in every state, drawn in every language (only tests).
//!
//! `CATOSTV_PICTURES=/tmp/updates cargo test -p catostv --lib ui::updates`
//! leaves a picture of each.

use crate::i18n::{tr, trial};
use crate::ui::preview::{Stage, view};
use crate::ui::shell as screen;
use catostv_core::display::DisplayPrefs;
use catostv_core::prefs::UiPrefs;
use catostv_core::running::Running;
use catostv_core::settings::{Category, ShellContext, SystemSnapshot, UpdatesView};
use catostv_core::shell::{Overlay, Page, Shell};
use catostv_core::updates::{Check, InstallState, Manifest, Versions, step};
use std::collections::BTreeSet;

/// The news of the next release, as `scripts/make-update.sh` takes them.
fn news() -> Vec<String> {
    let lines = include_str!("../../docs/whats-new.txt").lines();
    lines
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

fn scenes() -> Vec<(&'static str, UpdatesView)> {
    let release = |version: &str| Manifest {
        version: version.into(),
        notes: news(),
        ..Manifest::default()
    };
    let found = || Some(Ok(Check::Available(release("9.8.7.65-wii.43"))));
    let some = |v: &str| Some(v.to_string());
    let here = UpdatesView::default;
    vec![
        (
            "not-set-up",
            UpdatesView {
                check: Some(Ok(Check::NotSetUp)),
                ..here()
            },
        ),
        (
            "nothing-yet",
            UpdatesView {
                check: Some(Ok(Check::Nothing)),
                ..here()
            },
        ),
        (
            "looking",
            UpdatesView {
                checking: true,
                ..here()
            },
        ),
        (
            "newest",
            UpdatesView {
                check: Some(Ok(Check::UpToDate(release(catostv_core::env::version())))),
                ..here()
            },
        ),
        (
            "found",
            UpdatesView {
                check: found(),
                ..here()
            },
        ),
        (
            "working",
            UpdatesView {
                check: found(),
                install: Some(InstallState::Running("install".into(), Some(34))),
                ..here()
            },
        ),
        (
            "ready",
            UpdatesView {
                check: found(),
                versions: Versions {
                    ready: some("9.8.7.65-wii.43"),
                    ..Versions::default()
                },
                ..here()
            },
        ),
        (
            "no-space",
            UpdatesView {
                check: found(),
                install: Some(InstallState::Failed(
                    "Not enough space on the disk: %1 GB are needed".into(),
                    "3.4".into(),
                )),
                ..here()
            },
        ),
        (
            "did-not-start",
            UpdatesView {
                check: found(),
                versions: Versions {
                    failed: some("9.8.7.65-wii.43"),
                    ..Versions::default()
                },
                ..here()
            },
        ),
        (
            "way-back",
            UpdatesView {
                check: Some(Err("Can't reach the update server".into())),
                versions: Versions {
                    other: some("1.0.3.21-wii.1"),
                    ..Versions::default()
                },
                ..here()
            },
        ),
        (
            "way-back-same",
            UpdatesView {
                check: Some(Err("Can't reach the update server".into())),
                versions: Versions {
                    other: some("1.0.3.21-wii.2"),
                    ..Versions::default()
                },
                ..here()
            },
        ),
        (
            "other-edition",
            UpdatesView {
                check: Some(Ok(Check::Other(release("9.0")))),
                ..here()
            },
        ),
    ]
}

/// What the two root programs can say went wrong: their texts that begin like
/// a sentence.
fn reasons() -> Vec<String> {
    let programs = [
        include_str!("../../target-root/usr/local/lib/catostv/update"),
        include_str!("../../target-root/usr/local/lib/catostv/system-update"),
    ];
    let code = programs
        .iter()
        .flat_map(|p| p.lines())
        .filter(|l| !l.trim_start().starts_with('#') && !l.contains("\"\"\""));
    let sentence = |t: &&str| {
        t.starts_with(|c: char| c.is_ascii_uppercase() || c == '%')
            && t.contains(' ')
            && !t.contains(['{', '='])
            && !t.starts_with("%n")
    };
    code.flat_map(|l| l.split('"').skip(1).step_by(2))
        .filter(sentence)
        .map(str::to_string)
        .collect()
}

#[test]
fn every_state_is_drawn_in_every_language() {
    let (prefs, display) = (UiPrefs::default(), DisplayPrefs::default());
    let (media, running) = (Default::default(), Running::default());
    let mut wrong = BTreeSet::new();
    for locale in ["en", "zh-CN"] {
        let missing = trial::speak(locale, || {
            let mut stage = Stage::new();
            for (name, updates) in scenes() {
                let sys = SystemSnapshot {
                    updates,
                    ..SystemSnapshot::default()
                };
                let ctx = ShellContext {
                    apps: &[],
                    sys: &sys,
                    prefs: &prefs,
                    display: &display,
                    media: &media,
                    running: &running,
                };
                let mut shell = Shell::new();
                shell.page = Page::Settings;
                let all = Category::ALL.iter();
                shell.settings_cat = all.take_while(|c| **c != Category::Updates).count();
                shell.settings_rows_focus = true;
                shell.settings_row = 1;
                let mut look = |shell: &Shell, name: &str| {
                    stage.play(0.6, |c, now| {
                        view(shell, &ctx, now, |v| screen::draw(c, v));
                    });
                    stage.picture(&format!("{locale}-{name}"));
                    let whole =
                        |t: &str| !t.ends_with('…') || [tr("Checking…")].contains(&t.into());
                    for (i, a) in stage.texts().iter().enumerate() {
                        if !whole(&a.text) {
                            wrong.insert(format!("{locale}, {name}: cut off: {}", a.text));
                        }
                        for b in &stage.texts()[i + 1..] {
                            if a.rect.shrink(1.0).intersects(b.rect.shrink(1.0)) {
                                let both = format!("{} | {}", a.text, b.text);
                                wrong.insert(format!("{locale}, {name}: overlap: {both}"));
                            }
                        }
                    }
                };
                look(&shell, name);
                // The news: each is there, or counted among the others.
                if let Some(Ok(Check::Available(_))) = &sys.updates.check {
                    let news = news();
                    let shown = |n: &&String| stage.texts().iter().any(|t| t.text == **n);
                    let left = news.len() - news.iter().filter(shown).count();
                    let more = tr("And %1 more").replace("%1", &left.to_string());
                    if left > 0 && !stage.texts().iter().any(|t| t.text == more) {
                        wrong.insert(format!("{locale}, {name}: {left} of the news are missing"));
                    }
                }
                if name.starts_with("way-back") {
                    shell.overlays.push(Overlay::BackConfirm { index: 1 });
                    let hits = stage.play(0.6, |c, now| {
                        view(&shell, &ctx, now, |v| {
                            screen::draw_overlay(c, v, &shell.overlays[0]);
                        });
                    });
                    stage.picture(&format!("{locale}-{name}-asks"));
                    wrong.extend(stage.faults(&hits, 2));
                }
            }
            let reasons = reasons();
            assert!(reasons.len() > 30, "{reasons:?}");
            for text in &reasons {
                tr(text);
            }
            for what in ["check", "fetch", "prepare", "download", "install", "finish"] {
                tr(step(what));
            }
            for toast in [
                "CatosTV %1 is ready. The next restart brings it",
                "The update didn't work · Settings → Updates",
                "Version %1 didn't start. The TV went back",
                "CatosTV %1 is running now",
            ] {
                tr(toast);
            }
        });
        wrong.extend(missing.iter().map(|t| format!("no translation: {t:?}")));
    }
    let wrong: Vec<String> = wrong.into_iter().collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
