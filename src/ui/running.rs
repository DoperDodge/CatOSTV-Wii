//! The page "Running programs", and dialogs about what is open. Recents
//! itself is a page of the shell ([`super::shell`]).

use super::shell::{
    C, ShellView, button_column, face, focus_t, modal_header, modal_list, status_line, stranger,
    tr, uses,
};
use crate::theme::{self, Weight};
use crate::widgets::{self, ButtonStyle, ListRow};
use catostv_core::desk::{Card, Place};
use catostv_core::running::{Kind, Program, programs};
use catostv_core::settings::{AppView, ShellContext};
use catostv_core::shell::Target;
use catostv_core::shell::programs::{Dialog, ProgramOption, program_options};
use eframe::egui::Align2;
use std::borrow::Cow;

pub fn draw(c: &C, v: &ShellView, dialog: &Dialog) {
    match dialog {
        Dialog::CloseWith { card, index } => close_with(c, card, *index),
        Dialog::Programs { index, .. } => list(c, v, *index),
        Dialog::Program { key, still, index } => {
            let all = programs(v.ctx);
            if let Some(program) = all.iter().find(|p| p.key == *key) {
                one(c, v, program, *still, *index);
            }
        }
    }
}

/// Which programs go along with this one, as a sentence.
fn goes_along(card: &Card) -> String {
    match &card.with[..] {
        [one] => tr("%1 was opened from it and closes too.").replace("%1", one),
        all => tr("These were opened from it and close too: %1").replace("%1", &all.join(", ")),
    }
}

/// "Close Modrinth App?", when a game was opened from it.
fn close_with(c: &C, card: &Card, index: usize) {
    let m = widgets::modal(c, 640.0, 276.0);
    c.hit(m, Target::Item(usize::MAX));
    let (x, y) = c.to_design(m.min);
    let title = tr("Close %1?").replace("%1", &card.name);
    let top = modal_header(c, x, y, Some("close"), &title, 640.0);
    // (Two lines of it at most.)
    let text = c.fit(&goes_along(card), 1060.0, 15.0, Weight::Regular);
    c.paragraph(
        x + 36.0,
        top,
        568.0,
        &text,
        15.0,
        theme::text2(),
        Weight::Regular,
    );
    for (k, label) in ["Cancel", "Close"].iter().enumerate() {
        let t = focus_t(c, ("close-with", k), index == k);
        let rect = c.r(x + 36.0 + k as f32 * 292.0, y + 188.0, 276.0, 52.0);
        let style = match (index == k, k) {
            (false, _) => ButtonStyle::Secondary,
            (true, 0) => ButtonStyle::Primary,
            (true, _) => ButtonStyle::Danger,
        };
        widgets::button(c, rect, &tr(label), style, t);
        c.hit(rect, Target::Item(k));
    }
}

/// How this one is called: what CatosTV calls a part of itself is translated.
pub(crate) fn name(p: &Program) -> String {
    match p.kind {
        Kind::Hidden | Kind::System => tr(&p.name),
        _ => p.name.clone(),
    }
}

fn picture<'a>(p: &Program, apps: &'a [AppView]) -> Cow<'a, AppView> {
    let own = p.entry.and_then(|i| apps.get(i));
    match (&p.kind, own) {
        (Kind::Open(card), _) => face(card, apps),
        (_, Some(app)) => Cow::Borrowed(app),
        (kind, None) => {
            let icon = match kind {
                Kind::Android => "android",
                Kind::Hidden => "lock",
                Kind::System => "chip",
                _ => "window",
            };
            Cow::Owned(stranger(&p.name, icon, None))
        }
    }
}

/// What kind of program it is, in a few words.
fn about(p: &Program, ctx: &ShellContext) -> String {
    let card = match &p.kind {
        Kind::Open(card) => card,
        Kind::Background => return tr("In the background"),
        Kind::Android => return tr("With the apps it keeps ready"),
        Kind::Hidden => return tr("Their names are behind the PIN"),
        Kind::System => return String::new(),
    };
    let from = card.from.and_then(|i| ctx.apps.get(i));
    match (&card.title, from, &card.place) {
        // One of several windows.
        (Some(title), ..) => title.clone(),
        (_, Some(app), _) => tr("Opened from %1").replace("%1", &app.entry.name),
        (_, _, Place::App(_)) => tr("Runs without a window"),
        _ => String::new(),
    }
}

/// Everything that runs, and what it uses.
fn list(c: &C, v: &ShellView, index: usize) {
    const W: f32 = 760.0;
    const ROWS: usize = 8;
    let all = programs(v.ctx);
    let m = widgets::modal(c, W, 620.0);
    c.hit(m, Target::Item(usize::MAX));
    let (x, y) = c.to_design(m.min);
    let top = modal_header(c, x, y, Some("chip"), &tr("Running programs"), W);
    let words: Vec<[String; 3]> = all
        .iter()
        .map(|p| {
            [
                name(p),
                about(p, v.ctx),
                p.uses.map_or_else(String::new, uses),
            ]
        })
        .collect();
    let rows: Vec<ListRow> = words
        .iter()
        .map(|[name, about, uses]| ListRow {
            subtitle: about,
            value: uses,
            // Drawn below.
            icon: Some(""),
            ..ListRow::simple(name)
        })
        .collect();
    let seen = modal_list(c, "programs", x + 36.0, top, W - 72.0, &rows, index, ROWS);
    for (line, k) in seen.enumerate() {
        let app = picture(&all[k], v.ctx.apps);
        let row = c.r(x + 36.0, top + line as f32 * 60.0, W - 72.0, 52.0);
        widgets::row_app_icon(c, v.images, &app, row);
    }
}

/// What can be done with one of them.
fn one(c: &C, v: &ShellView, p: &Program, still: bool, index: usize) {
    const W: f32 = 520.0;
    let options = program_options(p, v.ctx);
    let mut notes = Vec::new();
    if still {
        notes.push(tr("It is still open. It may be asking something first."));
    }
    if let Kind::Open(card) = &p.kind
        && !card.with.is_empty()
    {
        notes.push(goes_along(card));
    }
    if options.contains(&ProgramOption::Stop) {
        notes.push(tr("Stopped at once, it can't save anything."));
    }
    // (Each of two lines at most.)
    let size = 15.0;
    let wide = W - 72.0;
    let notes: Vec<(String, f32)> = notes
        .into_iter()
        .map(|note| {
            let note = c.fit(&note, wide * 1.85, size, Weight::Regular);
            let lines = (c.text_width(&note, size, Weight::Regular) / (wide * 0.95)).ceil();
            (note, lines * 20.0 + 6.0)
        })
        .collect();
    let text: f32 = notes.iter().map(|(_, h)| h).sum();
    let h = 144.0 + text + options.len() as f32 * 62.0;
    let m = widgets::modal(c, W, h);
    c.hit(m, Target::Item(usize::MAX));
    let (x, y) = c.to_design(m.min);

    let app = picture(p, v.ctx.apps);
    let tile = c.r(x + 36.0, y + 30.0, 64.0, 64.0);
    c.fill(
        tile,
        18.0,
        theme::rgba(theme::app_rgb(&app.entry.accent), 70),
    );
    widgets::app_icon(c, v.images, &app, x + 68.0, y + 62.0, 34.0, 255);
    c.text(
        x + 118.0,
        y + 50.0,
        Align2::LEFT_CENTER,
        &c.fit(&name(p), W - 154.0, 22.0, Weight::Semibold),
        22.0,
        theme::text(),
        Weight::Semibold,
    );
    let about = p.uses.map_or_else(|| about(p, v.ctx), uses);
    let about = c.fit(&about, W - 154.0, 14.0, Weight::Regular);
    status_line(c, x + 118.0, y + 78.0, &about);

    let mut top = y + 112.0;
    for (note, h) in &notes {
        let ink = theme::text2();
        c.paragraph(x + 36.0, top, wide, note, size, ink, Weight::Regular);
        top += h;
    }
    let names: Vec<String> = options
        .iter()
        .map(|option| match option {
            ProgramOption::StopFrom(i) => {
                let from = v.ctx.apps.get(*i).map_or("", |a| &a.entry.name);
                tr(option.label()).replace("%1", from)
            }
            _ => tr(option.label()),
        })
        .collect();
    let labels: Vec<(&str, ButtonStyle)> = options
        .iter()
        .zip(&names)
        .map(|(option, name)| {
            let style = match option {
                ProgramOption::Show => ButtonStyle::Primary,
                ProgramOption::Close | ProgramOption::Stop | ProgramOption::StopFrom(_) => {
                    ButtonStyle::Danger
                }
                ProgramOption::RestartAndroid | ProgramOption::Back => ButtonStyle::Secondary,
            };
            (name.as_str(), style)
        })
        .collect();
    button_column(c, "program", x + 36.0, top + 8.0, wide, &labels, index);
}

#[cfg(test)]
mod tests;
