//! Store → Streaming services: a service's page with its ways to watch, and
//! the questions before its website is added or removed. Pure presentation of
//! `catostv_core::shell::services`: nothing here knows a service by name.
//!
//! A service is drawn as a letter in a colour. Their logos are theirs.

use super::shell::{C, ShellView, focus_t, modal_header, tr};
use crate::canvas::ease_out;
use crate::theme::{self, Rgb, Weight};
use crate::widgets::{self, ButtonStyle};
use crate::{icons, motion};
use catostv_core::desktop;
use catostv_core::providers::{self, Provider, Route, Status};
use catostv_core::shell::services::{self, Card, ServiceView};
use catostv_core::shell::{Overlay, StoreItem, Target};
use eframe::egui::{Align2, Color32};

pub fn draw(c: &C, v: &ShellView, service: &'static Provider, view: ServiceView, index: usize) {
    if view == ServiceView::Page {
        page(c, v, service, index);
        return;
    }
    // Its page stays where it is, behind the question.
    if let Some(Overlay::Service {
        service,
        view: ServiceView::Page,
        index,
    }) = v.shell.overlays.iter().rev().nth(1)
    {
        page(&c.passive(), v, service, *index);
        c.fill(c.screen, 0.0, theme::scrim());
    }
    let k = ease_out(c.appear(("service-question", service.id), motion::SHEET));
    let c = &c.translated(0.0, 16.0 * (1.0 - k)).opacity(k);
    question(c, service, view, index);
}

// ------------------------------------------------------------- in the Store

/// Its letter, in the colour its website's app has too.
pub fn mark(c: &C, service: &Provider, cx: f32, cy: f32, size: f32) {
    let r = c.r(cx - size / 2.0, cy - size / 2.0, size, size);
    c.fill(r, size * 0.26, theme::rgba(tint(service), 90));
    c.text(
        cx,
        cy,
        Align2::CENTER_CENTER,
        &desktop::monogram(service.name),
        size * 0.5,
        theme::text(),
        Weight::Semibold,
    );
}

/// The focused service at the top of the Store, in large type.
pub fn spotlight(c: &C, v: &ShellView, item: &StoreItem, x: f32) {
    let Some(service) = providers::by_item_id(&item.id) else {
        return;
    };
    mark(c, service, x + 64.0, 168.0, 84.0);
    let x = x + 156.0;
    c.text(
        x,
        128.0,
        Align2::LEFT_CENTER,
        &c.fit(service.name, 760.0, 34.0, Weight::Semibold),
        34.0,
        theme::text(),
        Weight::Semibold,
    );
    line(c, x, 168.0, &tr(service.blurb), 18.0, theme::text2());
    line(c, x, 196.0, &terms(service), 14.5, theme::text3());
    status(c, x, 222.0, services::status(service, v.ctx), 14.5);
}

/// The corner of its tile: a tick when one of its apps is there, a lock when
/// nothing plays it on CatosTV. Other items of the Store have none.
pub fn corner(c: &C, v: &ShellView, item: &StoreItem, x: f32, y: f32) {
    let Some(service) = providers::by_item_id(&item.id) else {
        return;
    };
    if services::is_there(service, v.ctx) {
        c.circle(x, y, 9.0, theme::rgb(theme::SUCCESS));
        icons::draw(c, "check", x, y, 11.0, theme::rgb(theme::BLACK));
    } else if services::status(service, v.ctx) == Status::Blocked {
        c.circle(x, y, 11.0, theme::glass_hi());
        icons::draw(c, "lock", x, y, 12.0, theme::text2());
    }
}

// ----------------------------------------------------------------- its page

const LEFT: f32 = 64.0;
const WIDTH: f32 = 1152.0;
const TOP: f32 = 234.0;
const GAP: f32 = 14.0;
/// Where the contents of a card begin: right of its icon.
const INSET: f32 = 88.0;

fn page(c: &C, v: &ShellView, service: &'static Provider, index: usize) {
    c.fill(c.screen, 0.0, theme::rgb(theme::BG_BOTTOM));
    c.background(Some(tint(service)), true);
    c.hit(c.screen, Target::Item(usize::MAX));

    let tile = c.r(LEFT, 64.0, 136.0, 136.0);
    c.shadow(tile, 30.0, 14.0, 40.0, theme::rgba(theme::BLACK, 110));
    c.fill(tile, 30.0, theme::glass_hi());
    c.outline(tile, 30.0, 1.0, theme::border());
    mark(c, service, LEFT + 68.0, 132.0, 96.0);
    c.text(
        228.0,
        70.0,
        Align2::LEFT_TOP,
        &c.fit(service.name, 980.0, 42.0, Weight::Semibold),
        42.0,
        theme::text(),
        Weight::Semibold,
    );
    line(c, 230.0, 142.0, &tr(service.blurb), 19.0, theme::text2());
    line(c, 230.0, 174.0, &terms(service), 16.0, theme::text3());

    let cards = services::cards(service, v.ctx);
    let blocked = cards.iter().all(|c| c.status == Status::Blocked);
    let mut first = 0;
    for (card, place) in cards.iter().zip(places(cards.len(), blocked)) {
        way(c, service, card, place, first, index);
        first += card.buttons.len();
    }
    if blocked {
        let y = 676.0;
        icons::draw(c, "tv", LEFT + 42.0, y, 20.0, theme::text2());
        let text = tr("To watch %1, connect a device it supports to another input of the TV.");
        let text = text.replace("%1", service.name);
        line(c, LEFT + INSET, y, &text, 17.0, theme::text2());
    }
}

/// The cards of a page: from where, and how high. `line`: there is a line of
/// text under them.
fn places(cards: usize, line: bool) -> impl Iterator<Item = (f32, f32)> {
    let bottom = if line { 648.0 } else { 692.0 };
    let gaps = GAP * cards.saturating_sub(1) as f32;
    let h = ((bottom - TOP - gaps) / cards.max(1) as f32).min(212.0);
    (0..cards).map(move |i| (TOP + i as f32 * (h + GAP), h))
}

/// One way to watch: what it is, how well it works here and why, and what
/// can be done. `first` is the place of its first button on the page.
fn way(c: &C, service: &Provider, card: &Card, (y, h): (f32, f32), first: usize, index: usize) {
    c.glass(c.r(LEFT, y, WIDTH, h), 26.0);
    let route = card.route;
    // Three to a page stand closer together.
    let tight = h < 170.0;
    let (head, body) = if tight { (28.0, 48.0) } else { (42.0, 70.0) };
    c.circle(LEFT + 44.0, y + head, 21.0, theme::glass_hi());
    let ink = theme::text();
    icons::draw(c, route.way.icon(), LEFT + 44.0, y + head, 21.0, ink);
    let x = LEFT + INSET;
    let name = tr(route.way.label());
    let after = x + c.text_width(&name, 20.0, Weight::Semibold) + 20.0;
    c.text(
        x,
        y + head,
        Align2::LEFT_CENTER,
        &name,
        20.0,
        ink,
        Weight::Semibold,
    );
    status(c, after, y + head, card.status, 15.0);

    // Its buttons, at the right.
    let labels: Vec<String> = card.buttons.iter().map(|b| tr(b.label())).collect();
    let widths: Vec<f32> = labels
        .iter()
        .map(|l| (c.text_width(l, 16.0, Weight::Semibold) + 56.0).max(136.0))
        .collect();
    let mut bx = LEFT + WIDTH - 28.0 - widths.iter().map(|w| w + 12.0).sum::<f32>() + 12.0;
    let room = bx - 32.0 - x;
    for (k, ((button, label), w)) in card.buttons.iter().zip(&labels).zip(widths).enumerate() {
        let rect = c.r(bx, y + h / 2.0 - 26.0, w, 52.0);
        let t = focus_t(c, ("service-button", first + k), index == first + k);
        let style = if button.primary() {
            ButtonStyle::Primary
        } else {
            ButtonStyle::Secondary
        };
        widgets::button(c, rect, label, style, t);
        c.hit(rect, Target::Item(first + k));
        bx += w + 12.0;
    }

    let (large, small) = if tight { (15.5, 14.0) } else { (18.5, 15.5) };
    let bottom = y + h - 14.0;
    let mut y = y + body;
    let text = tr(route.explanation());
    let (wide, ink2) = (room.min(840.0), theme::text2());
    y += c.paragraph(x, y, wide, &text, large, ink2, Weight::Regular) + 4.0;
    let mut facts = facts(service, card);
    if tight {
        facts.truncate(1);
    }
    // The lines under it share what is left of the card.
    let lines = facts.len() + usize::from(card.hint.is_some());
    let step = ((bottom - y) / lines.max(1) as f32).min(28.0);
    y += step / 2.0;
    if let Some(hint) = card.hint {
        icons::draw(c, "info", x + 7.0, y, small + 1.0, theme::accent());
        let hint = c.fit(&tr(hint), room - 24.0, small, Weight::Medium);
        let (left, medium) = (Align2::LEFT_CENTER, Weight::Medium);
        c.text(x + 24.0, y, left, &hint, small, ink, medium);
        y += step;
    }
    let names: Vec<String> = facts.iter().map(|(name, _)| tr(name)).collect();
    let column = names
        .iter()
        .map(|n| c.text_width(n, small, Weight::Regular))
        .fold(0.0, f32::max);
    for (name, (_, fact)) in names.iter().zip(&facts) {
        line(c, x, y, name, small, theme::text3());
        let fact = c.fit(fact, room - column - 14.0, small, Weight::Regular);
        line(c, x + column + 14.0, y, &fact, small, ink2);
        y += step;
    }
}

/// What it needs, what a test showed, and where the statements come from.
fn facts(service: &Provider, card: &Card) -> Vec<(&'static str, String)> {
    let Route { way, device, .. } = card.route;
    let needs = if device.is_empty() {
        way.runtime()
    } else {
        device
    };
    let mut places: Vec<String> = card
        .route
        .sources
        .iter()
        .map(|s| match s.place() {
            "ANDROID.md" => tr("CatosTV's Android guide"),
            place => place.to_owned(),
        })
        .collect();
    places.dedup();
    places.push(service.checked.to_owned());
    let tested = card.test.map(|t| ("Tested", t.line()));
    [
        Some(("Needs", tr(needs))),
        tested,
        Some(("Source", places.join(" · "))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

// ------------------------------------------------------------ the questions

fn question(c: &C, service: &Provider, view: ServiceView, index: usize) {
    const W: f32 = 640.0;
    let (icon, title, text, yes) = match view {
        ServiceView::Remove => (
            "trash",
            tr("Remove %1?").replace("%1", service.name),
            tr(
                "The app goes away, you are signed out, and everything Firefox keeps for this website is deleted.",
            ),
            "Remove",
        ),
        _ => (
            "lock",
            tr("Allow protected video?"),
            tr(
                "%1's films are copy-protected. To play them, Firefox downloads Widevine from Google. Widevine is closed-source software by Google and not part of CatosTV.",
            )
            .replace("%1", service.name),
            "Allow",
        ),
    };
    let m = widgets::modal(c, W, 296.0);
    c.hit(m, Target::Item(usize::MAX));
    let (mx, my) = c.to_design(m.min);
    let y = modal_header(c, mx, my, Some(icon), &title, W);
    let ink = theme::text2();
    c.paragraph(
        mx + 36.0,
        y - 6.0,
        W - 72.0,
        &text,
        17.0,
        ink,
        Weight::Regular,
    );
    for (k, label) in ["Cancel", yes].into_iter().enumerate() {
        let focused = index == k;
        let rect = c.r(mx + 36.0 + k as f32 * 292.0, my + 214.0, 276.0, 52.0);
        let style = match (focused, k, view) {
            (false, ..) => ButtonStyle::Secondary,
            (true, 1, ServiceView::Remove) => ButtonStyle::Danger,
            (true, ..) => ButtonStyle::Primary,
        };
        let t = focus_t(c, ("service-answer", k), focused);
        widgets::button(c, rect, &tr(label), style, t);
        c.hit(rect, Target::Item(k));
    }
}

// ------------------------------------------------------------------- pieces

fn tint(service: &Provider) -> Rgb {
    theme::app_rgb(desktop::accent_for(service.id))
}

/// Account and region.
fn terms(service: &Provider) -> String {
    [service.account, service.region]
        .into_iter()
        .filter(|t| !t.is_empty())
        .map(tr)
        .collect::<Vec<_>>()
        .join("  ·  ")
}

fn line(c: &C, x: f32, y: f32, text: &str, size: f32, color: Color32) {
    let text = c.fit(text, 1216.0 - x, size, Weight::Regular);
    c.text(
        x,
        y,
        Align2::LEFT_CENTER,
        &text,
        size,
        color,
        Weight::Regular,
    );
}

/// How well it works, in words and in a colour.
fn status(c: &C, x: f32, y: f32, status: Status, size: f32) {
    let color = match status {
        Status::Verified => theme::rgb(theme::SUCCESS),
        Status::Partly => theme::rgb(theme::WARNING),
        Status::Blocked => theme::rgb(theme::DANGER),
        Status::Untested => theme::text2(),
    };
    c.circle(x + 5.0, y, 4.5, color);
    c.text(
        x + 18.0,
        y,
        Align2::LEFT_CENTER,
        &tr(status.label()),
        size,
        color,
        Weight::Medium,
    );
}

#[cfg(test)]
mod tests;
