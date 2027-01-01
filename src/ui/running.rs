//! Dialogs about what is open. Recents itself is a page of the shell
//! ([`super::shell`]).

use super::shell::{C, focus_t, modal_header, tr};
use crate::theme::{self, Weight};
use crate::widgets::{self, ButtonStyle};
use catostv_core::desk::Card;
use catostv_core::shell::Target;

/// Which programs go along with this one, as a sentence.
fn goes_along(card: &Card) -> String {
    match &card.with[..] {
        [one] => tr("%1 was opened from it and closes too.").replace("%1", one),
        all => tr("These were opened from it and close too: %1").replace("%1", &all.join(", ")),
    }
}

/// "Close Modrinth App?", when a game was opened from it.
pub fn close_with(c: &C, card: &Card, index: usize) {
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

#[cfg(test)]
mod tests;
