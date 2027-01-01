//! Recents: a card for every open window, and for every app that runs
//! without one.

use super::*;
use crate::desk::{Card, Place};

/// What has the focus there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InRecents {
    #[default]
    Card,
    /// The X above it.
    Close,
    CloseAll,
}

#[derive(Debug, Clone, Default)]
pub struct Recents {
    /// The card in the middle, an index into [`crate::running::Running::cards`].
    pub card: usize,
    pub on: InRecents,
    /// Which one that is: it stays in the middle when others come or go.
    at: Option<(usize, Place)>,
}

impl Recents {
    pub(super) fn follow(&mut self, cards: &[Card]) {
        let place = |i: usize| cards.get(i).map(|c| &c.place);
        if let Some((i, was)) = &self.at
            && *i == self.card
            && place(*i) != Some(was)
            && let Some(now) = cards.iter().position(|c| c.place == *was)
        {
            self.card = now;
        }
        self.card = self.card.min(cards.len().saturating_sub(1));
        self.at = place(self.card).map(|p| (self.card, p.clone()));
        if cards.is_empty() {
            self.on = InRecents::Card;
        }
    }
}

/// What closes this card. An app ends with its last window; one window of
/// several, and a program of its own, is asked to close.
fn close(card: &Card, ctx: &ShellContext) -> Option<Effect> {
    let runs = |i: &usize| ctx.apps.get(*i).is_some_and(|a| a.running);
    let app = card.entry.filter(|_| card.title.is_none()).filter(runs);
    match (app, &card.place) {
        (Some(i), _) => Some(Effect::Close(i)),
        (None, Place::Window(id)) => Some(Effect::CloseWindow(*id)),
        (None, Place::App(_)) => None,
    }
}

/// Everything in Recents: the games first, then their launchers.
fn close_all(ctx: &ShellContext) -> Vec<Effect> {
    let (mut windows, mut apps) = (Vec::new(), Vec::new());
    for card in &ctx.running.cards {
        let runs = |i: &usize| ctx.apps.get(*i).is_some_and(|a| a.running);
        match (card.entry.filter(runs), &card.place) {
            (Some(i), _) if apps.contains(&Effect::Close(i)) => {}
            (Some(i), _) => apps.push(Effect::Close(i)),
            (None, Place::Window(id)) => windows.push(Effect::CloseWindow(*id)),
            (None, Place::App(_)) => {}
        }
    }
    windows.extend(apps);
    windows
}

fn show(card: &Card) -> Option<Effect> {
    match (&card.place, card.entry) {
        (Place::Window(id), _) => Some(Effect::ShowWindow(*id)),
        (Place::App(_), entry) => entry.map(Effect::Resume),
    }
}

impl Shell {
    /// The X on a card. What was opened from an app ends with it, and may
    /// have something to lose: asked first.
    fn close_card(&mut self, card: &Card, ctx: &ShellContext) -> Vec<Effect> {
        let effect = close(card, ctx);
        if matches!(effect, Some(Effect::Close(_))) && !card.with.is_empty() {
            self.overlays.push(Overlay::CloseWith {
                card: card.clone(),
                index: 0,
            });
            return vec![];
        }
        effect.into_iter().collect()
    }

    /// A sliding row of cards, an X above each and "Close all" centred under
    /// them. Up from a card focuses its X, Up from the X reaches the top bar;
    /// Down from a card reaches Close all, Up comes back.
    pub(super) fn handle_recents(&mut self, action: Action, ctx: &ShellContext) -> Vec<Effect> {
        let cards = &ctx.running.cards;
        self.recents.follow(cards);
        let Some(card) = cards.get(self.recents.card) else {
            match action {
                Action::Up => self.focus_recents_tab(),
                Action::Back => self.go_home(),
                _ => {}
            }
            return vec![];
        };
        let is_ok = matches!(action, Action::Ok | Action::OkLong);
        let focus = &mut self.recents;
        match (focus.on, action) {
            (_, Action::Back) => self.go_home(),
            (InRecents::CloseAll, _) if is_ok => return close_all(ctx),
            (InRecents::CloseAll, Action::Up) => focus.on = InRecents::Card,
            (InRecents::CloseAll, _) => {}
            (_, Action::Left) => focus.card = focus.card.saturating_sub(1),
            (_, Action::Right) => focus.card = (focus.card + 1).min(cards.len() - 1),
            (InRecents::Card, Action::Up) => focus.on = InRecents::Close,
            (InRecents::Card, Action::Down) => focus.on = InRecents::CloseAll,
            (InRecents::Close, Action::Up) => self.focus_recents_tab(),
            (InRecents::Close, Action::Down) => focus.on = InRecents::Card,
            (InRecents::Close, _) if is_ok => {
                focus.on = InRecents::Card;
                return self.close_card(card, ctx);
            }
            (InRecents::Card, Action::Ok) => return show(card).into_iter().collect(),
            (_, Action::OkLong | Action::Options) => {
                if let Some(i) = card.entry {
                    self.open_app_options(i, ctx, false);
                }
            }
            _ => {}
        }
        vec![]
    }

    fn focus_recents_tab(&mut self) {
        self.top_focus = true;
        self.top_index = top_index_of(Page::Recents);
    }

    pub(super) fn handle_close_with(&mut self, action: Action, ctx: &ShellContext) -> Vec<Effect> {
        let Some(Overlay::CloseWith { card, index }) = self.overlays.last_mut() else {
            return vec![];
        };
        match action {
            Action::Left | Action::Up => *index = 0,
            Action::Right | Action::Down => *index = 1,
            Action::Back => {
                self.overlays.pop();
            }
            Action::Ok | Action::OkLong => {
                let effect = (*index == 1).then(|| close(card, ctx)).flatten();
                self.overlays.pop();
                return effect.into_iter().collect();
            }
            _ => {}
        }
        vec![]
    }
}
