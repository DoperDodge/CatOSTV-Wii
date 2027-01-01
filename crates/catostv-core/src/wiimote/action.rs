//! What a button of the Wii Remote can do.
//!
//! Written in `wiimote.conf` as one word (`select`, `volume-up`), or as
//! `key:28` (an evdev key code), `pad:a` (a game controller button) and
//! `app:ID` (an app on Home).

use crate::uinput;

/// A button of the virtual game controller, by its Xbox name (as in
/// `crate::gamepad`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PadButton {
    A,
    B,
    X,
    Y,
    Lb,
    Rb,
    Lt,
    Rt,
    View,
    Menu,
    Guide,
    Ls,
    Rs,
    Up,
    Down,
    Left,
    Right,
}

impl PadButton {
    pub const ALL: [PadButton; 17] = [
        Self::A,
        Self::B,
        Self::X,
        Self::Y,
        Self::Lb,
        Self::Rb,
        Self::Lt,
        Self::Rt,
        Self::View,
        Self::Menu,
        Self::Guide,
        Self::Ls,
        Self::Rs,
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::A => "a",
            Self::B => "b",
            Self::X => "x",
            Self::Y => "y",
            Self::Lb => "lb",
            Self::Rb => "rb",
            Self::Lt => "lt",
            Self::Rt => "rt",
            Self::View => "view",
            Self::Menu => "menu",
            Self::Guide => "guide",
            Self::Ls => "ls",
            Self::Rs => "rs",
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::X => "X",
            Self::Y => "Y",
            Self::Lb => "LB",
            Self::Rb => "RB",
            Self::Lt => "LT",
            Self::Rt => "RT",
            Self::View => "View",
            Self::Menu => "Menu",
            Self::Guide => "Guide",
            Self::Ls => "LS",
            Self::Rs => "RS",
            Self::Up => "D-pad up",
            Self::Down => "D-pad down",
            Self::Left => "D-pad left",
            Self::Right => "D-pad right",
        }
    }

    /// The evdev button code; `None` for the D-pad and the triggers, which
    /// are axes (`super::pad`). `BTN_X`/`BTN_Y` follow what Xbox controllers
    /// report on Linux.
    pub fn code(self) -> Option<u16> {
        Some(match self {
            Self::A => 0x130,
            Self::B => 0x131,
            Self::X => 0x133,
            Self::Y => 0x134,
            Self::Lb => 0x136,
            Self::Rb => 0x137,

            Self::View => 0x13a,
            Self::Menu => 0x13b,
            Self::Guide => 0x13c,
            Self::Ls => 0x13d,
            Self::Rs => 0x13e,
            Self::Lt | Self::Rt | Self::Up | Self::Down | Self::Left | Self::Right => {
                return None;
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    /// OK: clicks where the hand points while the hand is on the screen,
    /// else presses OK.
    Select,
    Back,
    Options,
    Home,
    Quick,
    Power,
    PlayPause,
    Stop,
    Rewind,
    Forward,
    Previous,
    Next,
    VolumeUp,
    VolumeDown,
    Mute,
    Click,
    RightClick,
    MiddleClick,
    ScrollUp,
    ScrollDown,
    /// While held, moving the hand scrolls (like B in the Wii's browser).
    Grab,
    /// Put the pointer in the middle of the screen from here on.
    Recenter,
    /// Hand pointer on or off in the app in front.
    Pointer,
    /// The on-screen keyboard over the app in front, open or closed.
    Keyboard,
    NextProfile,
    /// A keyboard key (evdev code).
    Key(u16),
    Pad(PadButton),
    /// An app on Home, by its id.
    Launch(String),
}

/// Sections of the action list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Navigation,
    System,
    Media,
    Pointer,
    Keyboard,
    Controller,
    Apps,
}

impl Group {
    pub const ALL: [Group; 7] = [
        Self::Navigation,
        Self::Pointer,
        Self::Media,
        Self::System,
        Self::Keyboard,
        Self::Controller,
        Self::Apps,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Navigation => "Navigation",
            Self::System => "System",
            Self::Media => "Media",
            Self::Pointer => "Pointer",
            Self::Keyboard => "Keyboard keys",
            Self::Controller => "Game controller",
            Self::Apps => "Open an app",
        }
    }

    /// The actions of a section; `Apps` comes from what is installed.
    pub fn actions(self) -> Vec<Action> {
        use Action::*;
        match self {
            Self::Navigation => vec![Select, Back, Options, Up, Down, Left, Right],
            Self::System => vec![Home, Quick, Power, Keyboard, NextProfile],
            Self::Media => vec![
                PlayPause, Stop, Rewind, Forward, Previous, Next, VolumeUp, VolumeDown, Mute,
            ],
            Self::Pointer => vec![
                Click,
                RightClick,
                MiddleClick,
                ScrollUp,
                ScrollDown,
                Grab,
                Recenter,
                Pointer,
            ],
            Self::Keyboard => KEYS.iter().map(|&(code, _)| Key(code)).collect(),
            Self::Controller => PadButton::ALL.into_iter().map(Pad).collect(),
            Self::Apps => vec![],
        }
    }
}

/// The keyboard keys offered in Settings. Which of them an app listens to
/// is up to the app.
pub const KEYS: &[(u16, &str)] = &[
    (uinput::KEY_ENTER, "Enter"),
    (57, "Space"),
    (uinput::KEY_ESC, "Escape"),
    (15, "Tab"),
    (uinput::KEY_BACKSPACE, "Backspace"),
    (uinput::KEY_PAGEUP, "Page Up"),
    (uinput::KEY_PAGEDOWN, "Page Down"),
    (102, "Home key"),
    (107, "End"),
    (110, "Insert"),
    (111, "Delete"),
    (16, "Q"),
    (17, "W"),
    (18, "E"),
    (19, "R"),
    (20, "T"),
    (21, "Y"),
    (22, "U"),
    (23, "I"),
    (24, "O"),
    (25, "P"),
    (30, "A"),
    (31, "S"),
    (32, "D"),
    (33, "F"),
    (34, "G"),
    (35, "H"),
    (36, "J"),
    (37, "K"),
    (38, "L"),
    (44, "Z"),
    (45, "X"),
    (46, "C"),
    (47, "V"),
    (48, "B"),
    (49, "N"),
    (50, "M"),
    (2, "1"),
    (3, "2"),
    (4, "3"),
    (5, "4"),
    (6, "5"),
    (7, "6"),
    (8, "7"),
    (9, "8"),
    (10, "9"),
    (11, "0"),
    (59, "F1"),
    (60, "F2"),
    (61, "F3"),
    (62, "F4"),
    (63, "F5"),
    (64, "F6"),
    (65, "F7"),
    (66, "F8"),
    (67, "F9"),
    (68, "F10"),
    (87, "F11"),
    (88, "F12"),
    (uinput::KEY_BACK, "Browser back"),
    (159, "Browser forward"),
    (173, "Reload"),
    (uinput::KEY_INFO, "Info"),
    (uinput::KEY_RED, "Red button"),
    (uinput::KEY_GREEN, "Green button"),
    (uinput::KEY_YELLOW, "Yellow button"),
    (uinput::KEY_BLUE, "Blue button"),
];

/// The actions written as one word.
const WORDS: [(Action, &str, &str); 29] = [
    (Action::Up, "up", "Up"),
    (Action::Down, "down", "Down"),
    (Action::Left, "left", "Left"),
    (Action::Right, "right", "Right"),
    (Action::Select, "select", "OK"),
    (Action::Back, "back", "Back"),
    (Action::Options, "options", "Options"),
    (Action::Home, "home", "Home"),
    (Action::Quick, "quick", "Control Center"),
    (Action::Power, "power", "Power menu"),
    (Action::PlayPause, "play-pause", "Play / pause"),
    (Action::Stop, "stop", "Stop"),
    (Action::Rewind, "rewind", "Rewind"),
    (Action::Forward, "forward", "Fast forward"),
    (Action::Previous, "previous", "Previous"),
    (Action::Next, "next", "Next"),
    (Action::VolumeUp, "volume-up", "Volume up"),
    (Action::VolumeDown, "volume-down", "Volume down"),
    (Action::Mute, "mute", "Mute"),
    (Action::Click, "click", "Click"),
    (Action::RightClick, "right-click", "Right click"),
    (Action::MiddleClick, "middle-click", "Middle click"),
    (Action::ScrollUp, "scroll-up", "Scroll up"),
    (Action::ScrollDown, "scroll-down", "Scroll down"),
    (Action::Grab, "grab", "Scroll by hand"),
    (Action::Recenter, "recenter", "Centre the pointer"),
    (Action::Pointer, "pointer", "Hand pointer on / off"),
    (Action::Keyboard, "keyboard", "On-screen keyboard"),
    (Action::NextProfile, "next-profile", "Next button profile"),
];

impl Action {
    pub fn encode(&self) -> String {
        match self {
            Self::Key(code) => format!("key:{code}"),
            Self::Pad(b) => format!("pad:{}", b.name()),
            Self::Launch(id) => format!("app:{id}"),
            word => WORDS
                .iter()
                .find(|(a, ..)| a == word)
                .map(|(_, w, _)| (*w).to_string())
                .unwrap_or_default(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if let Some(code) = s.strip_prefix("key:") {
            let code: u16 = code.parse().ok()?;
            return KEYS
                .iter()
                .any(|&(c, _)| c == code)
                .then_some(Self::Key(code));
        }
        if let Some(name) = s.strip_prefix("pad:") {
            return PadButton::ALL
                .into_iter()
                .find(|b| b.name() == name)
                .map(Self::Pad);
        }
        if let Some(id) = s.strip_prefix("app:") {
            return valid_app(id).then(|| Self::Launch(id.to_string()));
        }
        WORDS
            .iter()
            .find(|(_, w, _)| *w == s)
            .map(|(a, ..)| a.clone())
    }

    /// Text for the screen: an English source string, and what `%1` in it
    /// stands for. An app is shown by its id here; the shell knows its name.
    pub fn label(&self) -> (&'static str, Option<String>) {
        match self {
            Self::Key(code) => (
                "Key: %1",
                Some(
                    KEYS.iter()
                        .find(|&&(c, _)| c == *code)
                        .map_or_else(|| code.to_string(), |&(_, n)| n.to_string()),
                ),
            ),
            Self::Pad(b) => ("Controller: %1", Some(b.label().to_string())),
            Self::Launch(id) => ("Open %1", Some(id.clone())),
            word => (
                WORDS
                    .iter()
                    .find(|(a, ..)| a == word)
                    .map_or("", |&(_, _, l)| l),
                None,
            ),
        }
    }

    /// One control for this is enough; a second one is only kept when the
    /// user says so. Keys, controller buttons and apps are the app's or the
    /// user's own business.
    pub fn exclusive(&self) -> bool {
        !matches!(self, Self::Key(_) | Self::Pad(_) | Self::Launch(_))
    }

    /// Repeats while held when it goes to CatosTV itself (keys sent to an
    /// app repeat there).
    pub fn repeats(&self) -> bool {
        matches!(
            self,
            Self::Up
                | Self::Down
                | Self::Left
                | Self::Right
                | Self::VolumeUp
                | Self::VolumeDown
                | Self::ScrollUp
                | Self::ScrollDown
        )
    }

    /// Does the same whoever points, and wherever.
    pub fn needs_no_hand(&self) -> bool {
        matches!(
            self,
            Self::Back
                | Self::Home
                | Self::Quick
                | Self::Power
                | Self::PlayPause
                | Self::Stop
                | Self::Rewind
                | Self::Forward
                | Self::Previous
                | Self::Next
                | Self::VolumeUp
                | Self::VolumeDown
                | Self::Mute
                | Self::NextProfile
                | Self::Key(_)
                | Self::Launch(_)
        )
    }

    /// The key this presses in an app; `None` for what is not a key.
    pub fn app_key(&self) -> Option<u16> {
        Some(match self {
            Self::Up => uinput::KEY_UP,
            Self::Down => uinput::KEY_DOWN,
            Self::Left => uinput::KEY_LEFT,
            Self::Right => uinput::KEY_RIGHT,
            Self::Select => uinput::KEY_ENTER,
            Self::Back => uinput::KEY_ESC,
            Self::Options => uinput::KEY_F2,
            Self::PlayPause => uinput::KEY_PLAYPAUSE,
            Self::Stop => uinput::KEY_STOPCD,
            Self::Rewind => uinput::KEY_REWIND,
            Self::Forward => uinput::KEY_FASTFORWARD,
            Self::Previous => uinput::KEY_PREVIOUSSONG,
            Self::Next => uinput::KEY_NEXTSONG,
            Self::Key(code) => *code,
            _ => return None,
        })
    }
}

/// An app id as CatosTV writes them: one line, not empty, not endless.
pub fn valid_app(id: &str) -> bool {
    !id.is_empty() && id.len() <= 200 && !id.chars().any(char::is_control) && id.trim() == id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Action> {
        Group::ALL
            .into_iter()
            .flat_map(Group::actions)
            .chain([Action::Launch("org.mozilla.firefox".into())])
            .collect()
    }

    #[test]
    fn every_action_is_offered_once_and_round_trips() {
        let all = all();
        for a in &all {
            assert_eq!(
                Action::parse(&a.encode()).as_ref(),
                Some(a),
                "{}",
                a.encode()
            );
            assert_eq!(all.iter().filter(|b| *b == a).count(), 1, "{a:?}");
            let (text, arg) = a.label();
            assert!(!text.is_empty(), "{a:?}");
            assert_eq!(text.contains("%1"), arg.is_some(), "{a:?}");
        }
        for (a, ..) in &WORDS {
            assert!(all.contains(a), "{a:?} cannot be picked in Settings");
        }
    }

    #[test]
    fn junk_is_not_an_action() {
        for s in [
            "",
            "nope",
            "key:",
            "key:99999",
            "key:1000",
            "pad:q",
            "app:",
            "app: x",
            "app:a\nb",
        ] {
            assert_eq!(Action::parse(s), None, "{s:?}");
        }
    }

    #[test]
    fn keys_can_be_pressed_by_the_virtual_keyboard() {
        let full: Vec<u16> = uinput::full_keyboard_keys().collect();
        for a in all() {
            if let Some(k) = a.app_key() {
                assert!(full.contains(&k), "{a:?} presses {k}");
            }
        }
    }

    #[test]
    fn xbox_button_codes() {
        // What an Xbox controller reports on Linux (BTN_X, BTN_Y).
        assert_eq!(PadButton::X.code(), Some(0x133));
        assert_eq!(PadButton::Y.code(), Some(0x134));
        assert_eq!(PadButton::Up.code(), None);
    }
}
