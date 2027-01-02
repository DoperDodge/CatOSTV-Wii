//! Reusable remote-controlled on-screen keyboard (OSK).
//!
//! Used by the installer Wi-Fi password page, shell Wi-Fi settings and Search,
//! and over websites and apps ([`crate::app_keyboard`]), which have their text
//! themselves: [`Keys`] are the keys alone, [`Osk`] is them with a text field.
//! The model is pure state; the GUI draws [`Keys::rows`] and highlights
//! [`Keys::focus`].
//!
//! Rules:
//! * D-pad moves between keys; Up/Down picks the key whose centre is closest
//!   horizontally, so rows with wide keys still feel natural.
//! * OK activates the focused key.
//! * Physical keyboard typing works at the same time. After a typed
//!   character, focus jumps to **Done** so a physical Enter submits instead
//!   of typing whatever key the remote cursor was resting on.
//! * Moving past an edge returns [`OskEvent::Edge`] so the parent screen can
//!   move focus elsewhere (e.g. from the Search keyboard to its results).

use crate::input::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Lower,
    Upper,
    Symbols,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Char(char),
    Shift,
    Symbols,
    Space,
    Erase,
    Done,
    /// Only over the apps: to the next box (Tab), Return, and the keyboard to
    /// the other end of the screen.
    Next,
    Enter,
    Move,
    /// Only in a terminal. Ctrl waits for the letter it is for.
    Escape,
    Ctrl,
    Arrow(Edge),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCap {
    pub kind: KeyKind,
    pub label: String,
    /// Width in grid units; every row sums to [`ROW_UNITS`].
    pub width: u8,
}

pub const ROW_UNITS: u8 = 10;
pub const ROWS: usize = 5;
/// Between the keys, and how high they are (the shell's design units).
pub const GAP: f32 = 7.0;
pub const KEY_H: f32 = 44.0;

/// A key's row and column.
pub type At = (usize, usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OskEvent {
    /// Focus moved or page changed; nothing for the parent to do.
    Moved,
    /// Text changed.
    Edited,
    /// Done was activated.
    Submitted,
    /// Focus tried to leave the keyboard in this direction.
    Edge(Edge),
    /// The action is not a keyboard action (Back, Home, ...).
    Unhandled,
}

/// What is typed into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
    /// A box of CatosTV's own.
    Field,
    /// Another program: the last row has what a real keyboard is used for
    /// there.
    App,
    /// A command line: the digits are with the symbols, and give way to what
    /// is needed all the time.
    Terminal,
}

/// The keys, and which of them has the focus.
#[derive(Debug, Clone)]
pub struct Keys {
    page: Page,
    row: usize,
    col: usize,
    used: For,
    /// Label for the Done key ("Connect", "Search", ...).
    done_label: String,
}

impl Keys {
    pub fn new(done_label: impl Into<String>) -> Self {
        Self {
            page: Page::Lower,
            row: 1,
            col: 0,
            used: For::Field,
            done_label: done_label.into(),
        }
    }

    /// For typing into other programs.
    pub fn for_apps() -> Self {
        Self {
            used: For::App,
            ..Self::new("Done")
        }
    }

    /// The program in front is a terminal, or is none.
    pub fn in_terminal(&mut self, terminal: bool) {
        self.used = if terminal { For::Terminal } else { For::App };
        self.set_focus(self.row, self.col);
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// `(row, column)` of the focused key within [`Self::rows`].
    pub fn focus(&self) -> At {
        (self.row, self.col)
    }

    /// Move focus to a key (pointer hover/click). Out-of-range positions
    /// are clamped, so a stale hit-test can never panic.
    pub fn set_focus(&mut self, row: usize, col: usize) {
        let rows = self.rows();
        self.row = row.min(rows.len() - 1);
        self.col = col.min(rows[self.row].len() - 1);
    }

    pub fn focused_key(&self) -> KeyCap {
        self.rows()[self.row][self.col].clone()
    }

    pub fn rows(&self) -> Vec<Vec<KeyCap>> {
        let chars = |s: &str| -> Vec<KeyCap> {
            s.chars()
                .map(|c| KeyCap {
                    kind: KeyKind::Char(c),
                    label: c.to_string(),
                    width: 1,
                })
                .collect()
        };
        let commands = || {
            let special = [
                (KeyKind::Escape, "esc"),
                (KeyKind::Ctrl, "ctrl"),
                (KeyKind::Arrow(Edge::Left), "left"),
                (KeyKind::Arrow(Edge::Down), "down"),
                (KeyKind::Arrow(Edge::Up), "up"),
                (KeyKind::Arrow(Edge::Right), "right"),
            ]
            .map(|(kind, label)| KeyCap {
                kind,
                label: label.into(),
                width: 1,
            });
            let (first, arrows) = special.split_at(2);
            [first, &chars("/|~*"), arrows].concat()
        };
        let (r1, r2, r3, r4) = match self.page {
            Page::Lower => ("1234567890", "qwertyuiop", "asdfghjkl@", "zxcvbnm-_."),
            Page::Upper => ("1234567890", "QWERTYUIOP", "ASDFGHJKL@", "ZXCVBNM-_."),
            Page::Symbols => ("1234567890", "!@#$%^&*()", "-_=+[]{};:", "'\",./?\\|~`"),
        };
        let shift = match self.page {
            Page::Lower => "ABC",
            Page::Upper | Page::Symbols => "abc",
        };
        let symbols = if self.page == Page::Symbols {
            "ABC"
        } else {
            "#+="
        };
        let done = self.done_label.as_str();
        let next = match self.used {
            For::Terminal => "tab",
            _ => "next",
        };
        let special: &[(KeyKind, &str, u8)] = if self.used != For::Field {
            &[
                (KeyKind::Shift, shift, 1),
                (KeyKind::Symbols, symbols, 1),
                (KeyKind::Space, "space", 3),
                (KeyKind::Erase, "delete", 1),
                (KeyKind::Next, next, 1),
                (KeyKind::Enter, "enter", 1),
                (KeyKind::Move, "move", 1),
                (KeyKind::Done, done, 1),
            ]
        } else {
            &[
                (KeyKind::Shift, shift, 2),
                (KeyKind::Symbols, symbols, 1),
                (KeyKind::Space, "space", 4),
                (KeyKind::Erase, "delete", 1),
                (KeyKind::Done, done, 2),
            ]
        };
        let special = special.iter().map(|&(kind, label, width)| KeyCap {
            kind,
            label: label.into(),
            width,
        });
        let first = match (self.used, self.page) {
            (For::Terminal, Page::Lower | Page::Upper) => commands(),
            _ => chars(r1),
        };
        vec![first, chars(r2), chars(r3), chars(r4), special.collect()]
    }

    /// Where the keys are when they are `w` wide: left, top, width, height.
    pub fn places(&self, w: f32) -> Vec<(At, KeyCap, [f32; 4])> {
        let unit = (w - GAP * (f32::from(ROW_UNITS) - 1.0)) / f32::from(ROW_UNITS);
        let mut all = Vec::new();
        for (ri, row) in self.rows().into_iter().enumerate() {
            let y = ri as f32 * (KEY_H + GAP);
            let mut x = 0.0;
            for (ci, key) in row.into_iter().enumerate() {
                let n = f32::from(key.width);
                let kw = unit * n + GAP * (n - 1.0);
                all.push(((ri, ci), key, [x, y, kw, KEY_H]));
                x += kw + GAP;
            }
        }
        all
    }

    /// The key there. What lies between two belongs to the nearer one.
    pub fn at(&self, w: f32, x: f32, y: f32) -> Option<At> {
        let near = GAP / 2.0;
        self.places(w)
            .into_iter()
            .find(|(_, _, [kx, ky, kw, kh])| {
                (kx - near..kx + kw + near).contains(&x) && (ky - near..ky + kh + near).contains(&y)
            })
            .map(|(at, ..)| at)
    }

    /// The focus goes to the next key there. `false`: there is none.
    pub fn step(&mut self, to: Edge) -> bool {
        let rows = self.rows();
        match to {
            Edge::Left if self.col > 0 => self.col -= 1,
            Edge::Right if self.col + 1 < rows[self.row].len() => self.col += 1,
            Edge::Up if self.row > 0 => {
                self.col = nearest_col(&rows[self.row], self.col, &rows[self.row - 1]);
                self.row -= 1;
            }
            Edge::Down if self.row + 1 < rows.len() => {
                self.col = nearest_col(&rows[self.row], self.col, &rows[self.row + 1]);
                self.row += 1;
            }
            _ => return false,
        }
        true
    }

    /// Like [`Self::step`], and from one end to the other.
    pub fn step_round(&mut self, to: Edge) {
        if self.step(to) {
            return;
        }
        let rows = self.rows();
        let last = rows.len() - 1;
        match to {
            Edge::Left => self.col = rows[self.row].len() - 1,
            Edge::Right => self.col = 0,
            Edge::Up => {
                self.col = nearest_col(&rows[0], self.col, &rows[last]);
                self.row = last;
            }
            Edge::Down => {
                self.col = nearest_col(&rows[last], self.col, &rows[0]);
                self.row = 0;
            }
        }
    }

    /// Capitals, and back.
    pub fn shift(&mut self) {
        self.page = match self.page {
            Page::Lower => Page::Upper,
            Page::Upper | Page::Symbols => Page::Lower,
        };
    }

    /// Press the focused key: says what it was, and turns the page if that is
    /// what it does.
    pub fn press(&mut self) -> KeyKind {
        let kind = self.focused_key().kind;
        if kind == KeyKind::Shift {
            self.shift();
        }
        self.page = match (kind, self.page) {
            (KeyKind::Symbols, Page::Symbols) => Page::Upper,
            (KeyKind::Symbols, _) => Page::Symbols,
            // One-shot capitals, like a phone keyboard.
            (KeyKind::Char(_), Page::Upper) => Page::Lower,
            (_, page) => page,
        };
        kind
    }
}

/// The keys and the text that is typed with them.
#[derive(Debug, Clone)]
pub struct Osk {
    keys: Keys,
    text: String,
    /// Caret position in characters (0 ..= text length).
    cursor: usize,
    /// The text field has focus (Up from the top key row): Left/Right
    /// move the caret, Backspace deletes before it.
    in_field: bool,
    pub max_len: usize,
    pub masked: bool,
}

impl Osk {
    pub fn new(masked: bool, done_label: impl Into<String>) -> Self {
        Self {
            keys: Keys::new(done_label),
            text: String::new(),
            cursor: 0,
            in_field: false,
            max_len: 63, // WPA2 passphrase maximum
            masked,
        }
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: &str) {
        self.text = text.chars().take(self.max_len).collect();
        self.cursor = self.text.chars().count();
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    /// Caret position (characters from the start).
    pub fn cursor(&self) -> usize {
        self.cursor.min(self.text.chars().count())
    }

    /// The text field (not a key) has focus.
    pub fn in_field(&self) -> bool {
        self.in_field
    }

    /// Display text split at the caret: (before, after).
    pub fn display_split(&self) -> (String, String) {
        let shown = self.display_text();
        let n = self.cursor();
        (
            shown.chars().take(n).collect(),
            shown.chars().skip(n).collect(),
        )
    }

    fn byte_at(&self, chars: usize) -> usize {
        self.text
            .char_indices()
            .nth(chars)
            .map_or(self.text.len(), |(i, _)| i)
    }

    fn erase(&mut self) -> OskEvent {
        let n = self.cursor();
        if n == 0 {
            return OskEvent::Moved;
        }
        let (a, b) = (self.byte_at(n - 1), self.byte_at(n));
        self.text.replace_range(a..b, "");
        self.cursor = n - 1;
        OskEvent::Edited
    }

    pub fn page(&self) -> Page {
        self.keys.page
    }

    /// Text as it should be displayed (bullets when masked).
    pub fn display_text(&self) -> String {
        if self.masked {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        }
    }

    pub fn focus(&self) -> At {
        self.keys.focus()
    }

    pub fn set_focus(&mut self, row: usize, col: usize) {
        self.keys.set_focus(row, col);
    }

    pub fn focused_key(&self) -> KeyCap {
        self.keys.focused_key()
    }

    pub fn rows(&self) -> Vec<Vec<KeyCap>> {
        self.keys.rows()
    }

    fn done_position(&self) -> (usize, usize) {
        (4, 4)
    }

    fn push_char(&mut self, c: char) -> OskEvent {
        if self.text.chars().count() < self.max_len {
            let n = self.cursor();
            let at = self.byte_at(n);
            self.text.insert(at, c);
            self.cursor = n + 1;
            OskEvent::Edited
        } else {
            OskEvent::Moved
        }
    }

    pub fn handle(&mut self, action: Action) -> OskEvent {
        if self.in_field {
            let n = self.cursor();
            return match action {
                Action::Left => {
                    self.cursor = n.saturating_sub(1);
                    OskEvent::Moved
                }
                Action::Right => {
                    self.cursor = (n + 1).min(self.text.chars().count());
                    OskEvent::Moved
                }
                Action::Down | Action::Ok => {
                    self.in_field = false;
                    OskEvent::Moved
                }
                Action::Up => OskEvent::Edge(Edge::Up),
                Action::Char(c) => self.push_char(c),
                Action::Erase => self.erase(),
                _ => OskEvent::Unhandled,
            };
        }
        let mut step = |to: Edge| match self.keys.step(to) {
            true => OskEvent::Moved,
            false => OskEvent::Edge(to),
        };
        match action {
            Action::Left => step(Edge::Left),
            Action::Right => step(Edge::Right),
            Action::Down => step(Edge::Down),
            Action::Up => match step(Edge::Up) {
                OskEvent::Edge(_) => {
                    // Into the text, to move the caret.
                    self.in_field = true;
                    OskEvent::Moved
                }
                moved => moved,
            },
            Action::Char(c) => {
                let ev = self.push_char(c);
                (self.keys.row, self.keys.col) = self.done_position();
                ev
            }
            Action::Erase => self.erase(),
            Action::Ok => match self.keys.press() {
                KeyKind::Char(c) => self.push_char(c),
                KeyKind::Space => self.push_char(' '),
                KeyKind::Erase => self.erase(),
                KeyKind::Done => OskEvent::Submitted,
                _ => OskEvent::Moved,
            },
            _ => OskEvent::Unhandled,
        }
    }
}

/// Index of the key in `to` whose horizontal centre is closest to the centre
/// of key `from_col` in `from`.
fn nearest_col(from: &[KeyCap], from_col: usize, to: &[KeyCap]) -> usize {
    let center = |row: &[KeyCap], i: usize| -> f32 {
        let start: u32 = row[..i].iter().map(|k| k.width as u32).sum();
        start as f32 + row[i].width as f32 / 2.0
    };
    let x = center(from, from_col);
    (0..to.len())
        .min_by(|&a, &b| {
            (center(to, a) - x)
                .abs()
                .partial_cmp(&(center(to, b) - x).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_has_the_keys_of_a_command_line() {
        let mut keys = Keys::for_apps();
        keys.set_focus(4, 7);
        keys.in_terminal(true);
        let labels = |keys: &Keys, row: usize| -> Vec<String> {
            keys.rows()[row].iter().map(|k| k.label.clone()).collect()
        };
        let first = "esc ctrl / | ~ * left down up right";
        assert_eq!(labels(&keys, 0).join(" "), first);
        assert_eq!(labels(&keys, 4)[4], "tab");
        keys.shift();
        assert_eq!(labels(&keys, 0).join(" "), first, "with capitals, too");
        // The digits are with the symbols.
        keys.set_focus(4, 1);
        assert_eq!(keys.press(), KeyKind::Symbols);
        assert_eq!(labels(&keys, 0).concat(), "1234567890");
        keys.in_terminal(false);
        keys.shift();
        assert_eq!(labels(&keys, 0).concat(), "1234567890");
        assert_eq!(labels(&keys, 4)[4], "next");
    }

    #[test]
    fn every_row_fills_the_grid() {
        for page in [Page::Lower, Page::Upper, Page::Symbols] {
            for mut k in [Keys::new("Done"), Keys::for_apps()] {
                k.page = page;
                assert_eq!(k.rows().len(), ROWS);
                for row in k.rows() {
                    let w: u32 = row.iter().map(|c| c.width as u32).sum();
                    assert_eq!(w, ROW_UNITS as u32, "{page:?}");
                }
            }
        }
    }

    #[test]
    fn every_place_belongs_to_the_nearest_key() {
        let k = Keys::for_apps();
        let w = 948.0;
        let places = k.places(w);
        let (_, _, [x, y, kw, kh]) = places.last().unwrap();
        assert!((x + kw - w).abs() < 0.01, "the last row fills it");
        assert_eq!(y + kh, ROWS as f32 * (KEY_H + GAP) - GAP);
        for (at, _, [x, y, kw, kh]) in places {
            assert_eq!(k.at(w, x + kw / 2.0, y + kh / 2.0), Some(at));
            let gap = k.at(w, x + kw + 2.0, y + kh + 2.0);
            assert_eq!(gap, Some(at), "just right of and below it");
        }
        assert_eq!(k.at(w, -4.0, 10.0), None);
        assert_eq!(k.at(w, w + 4.0, 10.0), None);
        assert_eq!(k.at(w, 10.0, 260.0), None);
    }

    #[test]
    fn over_the_apps_the_focus_goes_round() {
        let mut k = Keys::for_apps();
        assert_eq!(k.focused_key().label, "q");
        k.step_round(Edge::Left);
        assert_eq!(k.focused_key().label, "p");
        k.step_round(Edge::Right);
        assert_eq!(k.focused_key().label, "q");
        k.step_round(Edge::Up);
        k.step_round(Edge::Up);
        assert_eq!(k.focused_key().kind, KeyKind::Shift);
        k.step_round(Edge::Down);
        assert_eq!(k.focused_key().label, "1");
        k.step_round(Edge::Down);
        assert_eq!(k.focused_key().label, "q");
    }

    #[test]
    fn type_with_remote() {
        let mut k = Osk::new(false, "Done");
        // starts on 'q'
        assert_eq!(k.focused_key().label, "q");
        assert_eq!(k.handle(Action::Ok), OskEvent::Edited);
        k.handle(Action::Right); // w
        k.handle(Action::Ok);
        assert_eq!(k.text(), "qw");
        // Shift is one-shot.
        k.handle(Action::Down);
        k.handle(Action::Down);
        k.handle(Action::Down); // special row
        let key = k.focused_key();
        assert_eq!(key.kind, KeyKind::Shift, "{key:?}");
        k.handle(Action::Ok);
        assert_eq!(k.page(), Page::Upper);
        k.handle(Action::Up); // row 3, upper
        k.handle(Action::Ok);
        assert_eq!(k.page(), Page::Lower);
        assert_eq!(k.text(), "qwZ");
    }

    #[test]
    fn vertical_moves_pick_nearest_key() {
        let mut k = Osk::new(false, "Done");
        // go to 'p' (row 1, last column)
        for _ in 0..9 {
            k.handle(Action::Right);
        }
        assert_eq!(k.focused_key().label, "p");
        k.handle(Action::Down);
        k.handle(Action::Down);
        k.handle(Action::Down);
        assert_eq!(k.focused_key().kind, KeyKind::Done);
        // Done spans units 8..10 (centre 9.0); '_' (8.5) and '.' (9.5) tie,
        // and ties resolve to the leftmost key.
        k.handle(Action::Up);
        assert_eq!(k.focused_key().label, "_");
    }

    #[test]
    fn edges_are_reported() {
        let mut k = Osk::new(false, "Done");
        assert_eq!(k.handle(Action::Left), OskEvent::Edge(Edge::Left));
        k.handle(Action::Up); // row 0
        k.handle(Action::Up); // into the text field
        assert!(k.in_field());
        assert_eq!(k.handle(Action::Up), OskEvent::Edge(Edge::Up));
        k.handle(Action::Down);
        assert!(!k.in_field());
        for _ in 0..9 {
            k.handle(Action::Right);
        }
        assert_eq!(k.handle(Action::Right), OskEvent::Edge(Edge::Right));
    }

    #[test]
    fn physical_typing_moves_focus_to_done() {
        let mut k = Osk::new(true, "Connect");
        k.handle(Action::Char('h'));
        k.handle(Action::Char('i'));
        assert_eq!(k.text(), "hi");
        assert_eq!(k.display_text(), "••");
        assert_eq!(k.focused_key().kind, KeyKind::Done);
        assert_eq!(k.focused_key().label, "Connect");
        assert_eq!(k.handle(Action::Ok), OskEvent::Submitted);
        assert_eq!(k.handle(Action::Erase), OskEvent::Edited);
        assert_eq!(k.text(), "h");
    }

    #[test]
    fn max_len_is_enforced() {
        let mut k = Osk::new(false, "Done");
        k.max_len = 3;
        for c in "abcdef".chars() {
            k.handle(Action::Char(c));
        }
        assert_eq!(k.text(), "abc");
    }

    #[test]
    fn back_is_not_a_keyboard_action() {
        let mut k = Osk::new(false, "Done");
        assert_eq!(k.handle(Action::Back), OskEvent::Unhandled);
        assert_eq!(k.handle(Action::Home), OskEvent::Unhandled);
    }

    #[test]
    fn caret_moves_inside_the_text() {
        let mut k = Osk::new(false, "Done");
        for c in "helo".chars() {
            k.handle(Action::Char(c));
        }
        k.handle(Action::Up); // Done row → row 3
        for _ in 0..4 {
            k.handle(Action::Up);
        }
        assert!(k.in_field());
        k.handle(Action::Left);
        assert_eq!(k.cursor(), 3);
        k.handle(Action::Char('l'));
        assert_eq!(k.text(), "hello");
        assert_eq!(k.display_split(), ("hell".into(), "o".into()));
        k.handle(Action::Erase);
        k.handle(Action::Erase);
        assert_eq!(k.text(), "heo");
        assert_eq!(k.cursor(), 2);
        for _ in 0..5 {
            k.handle(Action::Right);
        }
        assert_eq!(k.cursor(), 3);
        k.set_text("ab");
        assert_eq!(k.cursor(), 2);
    }
}
