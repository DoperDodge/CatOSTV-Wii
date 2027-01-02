//! The page "Running programs", and the questions when something is closed.

use super::recents::{Kept, close, show};
use super::*;
use crate::apps::AppSource;
use crate::desk::{Card, Place};
use crate::hidden_apps::Goal;
use crate::running::{Kind, Program, programs};

#[derive(Debug, Clone)]
pub enum Dialog {
    /// "Close Modrinth App?": what was opened from it ends with it. Cancel
    /// (0) / Close (1).
    CloseWith { card: Card, index: usize },
    /// Everything that runs.
    Programs { index: usize, kept: Kept<String> },
    /// What can be done with one of them ([`Program::key`]).
    Program {
        key: String,
        /// It was asked to close, and is still there.
        still: bool,
        index: usize,
    },
}

impl Dialog {
    pub fn programs() -> Self {
        Self::Programs {
            index: 0,
            kept: Kept::default(),
        }
    }

    pub(super) fn index_mut(&mut self) -> &mut usize {
        match self {
            Self::CloseWith { index, .. }
            | Self::Programs { index, .. }
            | Self::Program { index, .. } => index,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramOption {
    Show,
    Close,
    Stop,
    /// Nobody knows its processes: it ends with the app it was opened from.
    StopFrom(usize),
    RestartAndroid,
    Back,
}

impl ProgramOption {
    pub fn label(self) -> &'static str {
        match self {
            Self::Show => "Switch to it",
            Self::Close => "Close",
            Self::Stop => "Stop at once",
            Self::StopFrom(_) => "Stop it and %1",
            Self::RestartAndroid => "Restart Android",
            Self::Back => "Back",
        }
    }
}

/// An app that CatosTV has started itself.
fn started(card: &Card, ctx: &ShellContext) -> Option<usize> {
    let runs = |i: &usize| ctx.apps.get(*i).is_some_and(|a| a.running);
    card.entry.filter(runs)
}

pub fn program_options(p: &Program, ctx: &ShellContext) -> Vec<ProgramOption> {
    use ProgramOption::*;
    let android = |i: usize| matches!(ctx.apps[i].entry.source, AppSource::Android { .. });
    let mut options = match &p.kind {
        Kind::Open(card) => {
            let stop = match started(card, ctx) {
                // Closing an Android app ends it at once.
                Some(i) => (!android(i)).then_some(Stop),
                None if p.parts.is_empty() => card.from.map(StopFrom),
                None => Some(Stop),
            };
            [Some(Show), Some(Close), stop]
                .into_iter()
                .flatten()
                .collect()
        }
        Kind::Background => vec![Close, Stop],
        Kind::Android => vec![RestartAndroid],
        Kind::Hidden | Kind::System => vec![],
    };
    options.push(Back);
    options
}

impl Shell {
    pub fn open_programs(&mut self) {
        self.overlays.push(Overlay::Running(Dialog::programs()));
    }

    /// What everything uses is on the screen.
    pub fn shows_usage(&self) -> bool {
        let running = |o: &Overlay| matches!(o, Overlay::Running(_));
        self.page == Page::Recents || self.overlays.iter().any(running)
    }

    /// This window was asked to close some seconds ago. Its program may be
    /// asking something itself, or hang.
    pub fn still_open(&mut self, window: u64, ctx: &ShellContext) {
        let card = |c: &&Card| c.place == Place::Window(window);
        let there = ctx.running.cards.iter().any(|c| card(&c));
        let here = match self.overlay() {
            None => self.page == Page::Recents,
            Some(o) => matches!(o, Overlay::Running(Dialog::Programs { .. })),
        };
        if there && here {
            self.overlays.push(Overlay::Running(Dialog::Program {
                key: format!("window {window}"),
                still: true,
                index: 0,
            }));
        }
    }

    pub(super) fn running_len(&self, dialog: &Dialog, ctx: &ShellContext) -> usize {
        match dialog {
            Dialog::CloseWith { .. } => 2,
            Dialog::Programs { .. } => programs(ctx).len(),
            Dialog::Program { key, .. } => {
                let all = programs(ctx);
                let program = all.iter().find(|p| p.key == *key);
                program.map_or(1, |p| program_options(p, ctx).len())
            }
        }
    }

    /// Programs come and go while their list is shown.
    pub(super) fn clamp_programs(&mut self, ctx: &ShellContext) {
        let running = |o: &Overlay| matches!(o, Overlay::Running(_));
        if !self.overlays.iter().any(running) {
            return;
        }
        let keys: Vec<String> = programs(ctx).into_iter().map(|p| p.key).collect();
        self.overlays.retain_mut(|o| match o {
            Overlay::Running(Dialog::CloseWith { card, .. }) => {
                let now = ctx.running.cards.iter().find(|c| c.place == card.place);
                let asks = now.filter(|c| !c.with.is_empty());
                asks.inspect(|c| *card = (*c).clone()).is_some()
            }
            Overlay::Running(Dialog::Programs { index, kept }) => {
                *index = kept.follow(*index, &keys);
                true
            }
            Overlay::Running(Dialog::Program { key, .. }) => keys.contains(key),
            _ => true,
        });
    }

    pub(super) fn handle_running(&mut self, action: Action, ctx: &ShellContext) -> Vec<Effect> {
        self.clamp_programs(ctx);
        let len = match self.overlay() {
            Some(Overlay::Running(dialog)) => self.running_len(dialog, ctx),
            _ => return vec![],
        };
        let Some(Overlay::Running(dialog)) = self.overlays.last_mut() else {
            return vec![];
        };
        // Two buttons side by side, or one below the other.
        let (back, on) = match dialog {
            Dialog::CloseWith { .. } => (
                matches!(action, Action::Left | Action::Up),
                matches!(action, Action::Right | Action::Down),
            ),
            _ => (action == Action::Up, action == Action::Down),
        };
        if back || on {
            let index = dialog.index_mut();
            *index = step(*index, if on { 1 } else { -1 }, len);
            return vec![];
        }
        if action == Action::Back {
            self.overlays.pop();
            return vec![];
        }
        if !matches!(action, Action::Ok | Action::OkLong | Action::Options) {
            return vec![];
        }
        match dialog {
            Dialog::CloseWith { card, index } => {
                let effect = (*index == 1).then(|| close(card, ctx)).flatten();
                self.overlays.pop();
                effect.into_iter().collect()
            }
            Dialog::Programs { index, .. } => {
                match programs(ctx).get(*index) {
                    Some(p) if p.kind == Kind::Hidden => {
                        self.request_hidden_apps(Goal::Browse, ctx);
                    }
                    Some(p) if p.kind != Kind::System => {
                        self.overlays.push(Overlay::Running(Dialog::Program {
                            key: p.key.clone(),
                            still: false,
                            index: 0,
                        }));
                    }
                    _ => {}
                }
                vec![]
            }
            Dialog::Program { key, index, .. } => {
                let all = programs(ctx);
                let program = all.iter().find(|p| p.key == *key);
                let option = program.and_then(|p| {
                    let options = program_options(p, ctx);
                    Some((p, *options.get(*index)?))
                });
                self.overlays.pop();
                option.map_or_else(Vec::new, |(p, option)| self.do_with(p, option, ctx))
            }
        }
    }

    fn do_with(&mut self, p: &Program, option: ProgramOption, ctx: &ShellContext) -> Vec<Effect> {
        let card = match &p.kind {
            Kind::Open(card) => Some(card),
            _ => None,
        };
        let effect = match option {
            ProgramOption::Show => {
                self.overlays.clear();
                card.and_then(show)
            }
            ProgramOption::Close => match card {
                // (What goes along with it is said in the dialog.)
                Some(card) => close(card, ctx),
                None => Some(Effect::CloseProgram(p.parts.clone())),
            },
            ProgramOption::Stop => Some(match card.and_then(|c| started(c, ctx)) {
                Some(i) => Effect::StopApp(i),
                None => Effect::StopProgram(p.parts.clone()),
            }),
            ProgramOption::StopFrom(i) => Some(Effect::StopApp(i)),
            ProgramOption::RestartAndroid => {
                let busy = ctx.sys.android_restarting || ctx.sys.android_repairing;
                (!busy).then_some(Effect::AndroidRestart)
            }
            ProgramOption::Back => None,
        };
        effect.into_iter().collect()
    }
}
