//! What `catostv-overlay` is told. By `catostv-inputd`: where each Wii Remote's
//! hand is and how it looks. One datagram is the whole state of a hand, so
//! one that gets lost is made up for by the next; while a hand is shown it is
//! told again at least every [`AGAIN`], and a hand nobody speaks of for
//! [`FORGOTTEN`] goes by itself (the service ended). And what its keyboard has to
//! know: clicks of mouse mode, text boxes in Android. By the shell: whether
//! there is something to press under the hand on its pages, when the keyboard
//! is to open or close, and what the performance display says.

use crate::ipc;
use crate::power::boot_seconds;
use crate::wiimote::seat::Id;
use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const AGAIN: Duration = Duration::from_millis(500);
pub const FORGOTTEN: Duration = Duration::from_millis(1600);

/// A hand on the screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hand {
    /// Whose it is: 1 to 4.
    pub id: Id,
    /// The display it is on; empty: the first.
    pub display: String,
    /// Where the tip of its finger is (shares of the display).
    pub x: f64,
    pub y: f64,
    /// Degrees clockwise.
    pub roll: i16,
    /// It presses.
    pub pressed: bool,
    /// It holds on to something and moves it.
    pub holds: bool,
    /// It opens where there is nothing to press ([`News::On`]): it leads, and is
    /// on CatosTV's own pages.
    pub opens: bool,
    /// What it is on, where the app shows nothing of that by itself: left,
    /// top, right, bottom (shares of the display).
    pub frame: Option<[f64; 4]>,
}

/// The performance display: a small table in the corner of a display.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sheet {
    /// Empty: the first.
    pub display: String,
    /// A row of one cell goes across.
    pub rows: Vec<Vec<String>>,
}

/// One message.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Hand(Hand),
    Gone(Id),
    /// The hand that leads is on something to press, or on nothing.
    On(bool),
    /// Mouse mode clicked: that may lead to a text box.
    Click,
    /// A press in Android led to this text box (left, top, right, bottom:
    /// shares of the display; `true`: it takes several lines), or nobody
    /// writes there any more.
    Text(Option<([f64; 4], bool)>),
    /// The keyboard is to open or to close; `None`: the other way round.
    Keyboard(Option<bool>),
    /// Told again every few seconds as long as it is there.
    Sheet(Option<Sheet>),
}

impl News {
    pub fn encode(&self) -> String {
        match self {
            Self::Gone(id) => format!("gone {id}"),
            Self::On(something) => format!("on {}", u8::from(*something)),
            Self::Click => "click".into(),
            Self::Text(None) => "text".into(),
            Self::Text(Some((sides, lines))) => {
                let lines = if *lines { " lines" } else { "" };
                format!("text{}{lines}", shares(sides))
            }
            Self::Sheet(None) => "sheet".into(),
            Self::Sheet(Some(sheet)) => {
                // (A name can have anything in it.)
                let plain = |cell: &String| cell.replace(char::is_control, " ");
                let row = |row: &Vec<String>| {
                    let cells: Vec<String> = row.iter().map(plain).collect();
                    format!("\n{}", cells.join("\t"))
                };
                let rows: String = sheet.rows.iter().map(row).collect();
                format!("sheet {}{rows}", sheet.display)
            }
            Self::Keyboard(on) => match on {
                Some(true) => "keyboard on",
                Some(false) => "keyboard off",
                None => "keyboard toggle",
            }
            .into(),
            Self::Hand(h) => {
                let display = if h.display.is_empty() {
                    "-"
                } else {
                    &h.display
                };
                let mut how = String::from("-");
                for (is, letter) in [(h.pressed, 'p'), (h.holds, 'h'), (h.opens, 'o')] {
                    if is {
                        how.push(letter);
                    }
                }
                let frame = h.frame.as_ref().map(shares).unwrap_or_default();
                format!(
                    "hand {} {display} {:.5} {:.5} {} {how}{frame}",
                    h.id, h.x, h.y, h.roll
                )
            }
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        if let Some(sheet) = text.strip_prefix("sheet ") {
            let (display, rows) = sheet.split_once('\n')?;
            let row = |row: &str| row.split('\t').map(String::from).collect();
            return Some(Self::Sheet(Some(Sheet {
                display: display.into(),
                rows: rows.split('\n').map(row).collect(),
            })));
        }
        let words: Vec<&str> = text.split_ascii_whitespace().collect();
        let share = |w: &str| w.parse().ok().filter(|v| (0.0..=1.0).contains(v));
        let frame = |words: &[&str]| {
            let sides: Vec<f64> = words.iter().map(|w| share(w)).collect::<Option<_>>()?;
            match sides[..] {
                [l, t, r, b] if l < r && t < b => Some([l, t, r, b]),
                _ => None,
            }
        };
        Some(match words[..] {
            ["gone", id] => Self::Gone(id.parse().ok()?),
            ["on", "0"] => Self::On(false),
            ["on", "1"] => Self::On(true),
            ["click"] => Self::Click,
            ["sheet"] => Self::Sheet(None),
            ["text"] => Self::Text(None),
            ["text", ref sides @ .., "lines"] => Self::Text(Some((frame(sides)?, true))),
            ["text", ref sides @ ..] => Self::Text(Some((frame(sides)?, false))),
            ["keyboard", "on"] => Self::Keyboard(Some(true)),
            ["keyboard", "off"] => Self::Keyboard(Some(false)),
            ["keyboard", "toggle"] => Self::Keyboard(None),
            ["hand", id, display, x, y, roll, how, ref sides @ ..] => Self::Hand(Hand {
                id: id.parse().ok()?,
                display: if display == "-" { "" } else { display }.into(),
                x: share(x)?,
                y: share(y)?,
                roll: (roll.parse().ok()).filter(|r| (-180..=180).contains(r))?,
                pressed: how.contains('p'),
                holds: how.contains('h'),
                opens: how.contains('o'),
                frame: match sides {
                    [] => None,
                    sides => Some(frame(sides)?),
                },
            }),
            _ => return None,
        })
    }
}

/// Shares of a display, each after a space.
fn shares(sides: &[f64; 4]) -> String {
    sides.iter().map(|side| format!(" {side:.4}")).collect()
}

/// Where `catostv-overlay` listens.
pub fn socket_path() -> PathBuf {
    ipc::socket("catostv-overlay")
}

/// Tell it something now and then, without ever waiting for it.
pub fn tell(news: &News) -> io::Result<()> {
    let socket = UnixDatagram::unbound()?;
    socket.set_nonblocking(true)?;
    socket.send_to(news.encode().as_bytes(), socket_path())?;
    Ok(())
}

/// A button of a Wii Remote goes down. Only when that was is kept.
///
/// A hand moves all the time. So the compositor can't tell whether somebody
/// does something while it is there ([`crate::idle`]).
pub fn pressed() {
    let _ = press_in(&pressed_path());
}

/// So long ago a button went down last.
pub fn last_press() -> Option<Duration> {
    last_press_in(&pressed_path())
}

fn pressed_path() -> PathBuf {
    crate::env::runtime_dir().join("catostv-wii-pressed")
}

fn press_in(file: &Path) -> Option<()> {
    let now = boot_seconds()?;
    std::fs::write(file, format!("{now}\n")).ok()
}

fn last_press_in(file: &Path) -> Option<Duration> {
    let then: f64 = std::fs::read_to_string(file).ok()?.trim().parse().ok()?;
    let ago = boot_seconds()? - then;
    let known = then >= 0.0 && ago >= 0.0;
    known.then(|| Duration::from_secs_f64(ago))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_known_when_a_button_went_down() {
        let dir = crate::testutil::TempDir::new("pressed");
        let file = dir.path().join("pressed");
        assert_eq!(last_press_in(&file), None);
        std::fs::write(&file, "1.5\n").unwrap();
        let long = last_press_in(&file).unwrap();
        press_in(&file).unwrap();
        let ago = last_press_in(&file).unwrap();
        assert!(
            ago < Duration::from_secs(1) && ago < long,
            "{ago:?} {long:?}"
        );
        for odd in ["", "x", "1e99", "-3", "NaN"] {
            std::fs::write(&file, odd).unwrap();
            assert_eq!(last_press_in(&file), None, "{odd}");
        }
    }

    #[test]
    fn what_is_told_is_understood() {
        let hand = Hand {
            id: 2,
            display: "HDMI-A-1".into(),
            x: 0.25,
            y: 1.0,
            roll: -37,
            pressed: true,
            holds: false,
            opens: true,
            frame: None,
        };
        let text = News::Hand(hand.clone()).encode();
        assert_eq!(text, "hand 2 HDMI-A-1 0.25000 1.00000 -37 -po");
        for news in [
            News::Hand(hand.clone()),
            News::Hand(Hand {
                display: String::new(),
                holds: true,
                opens: false,
                ..hand
            }),
            News::Hand(Hand::default()),
            News::Hand(Hand {
                frame: Some([0.25, 0.0, 0.5, 1.0]),
                ..Hand::default()
            }),
            News::Gone(4),
            News::On(true),
            News::On(false),
            News::Click,
            News::Text(None),
            News::Text(Some(([0.25, 0.0, 0.5, 1.0], false))),
            News::Text(Some(([0.25, 0.0, 0.5, 1.0], true))),
            News::Sheet(None),
            News::Sheet(Some(Sheet {
                display: "HDMI-A-1".into(),
                rows: vec![
                    vec!["1920 × 1080 · 60 Hz".into()],
                    vec![String::new(), "处理器".into(), "Graphics".into()],
                ],
            })),
            News::Keyboard(None),
            News::Keyboard(Some(true)),
            News::Keyboard(Some(false)),
        ] {
            assert_eq!(News::parse(&news.encode()), Some(news));
        }
    }

    #[test]
    fn nonsense_is_not() {
        for text in [
            "",
            "hand",
            "hand 1",
            "gone",
            "gone x",
            "gone 1 2",
            "wave 1",
            "on",
            "on 2",
            "on 1 1",
            "click 1",
            "text 0.1",
            "text lines",
            "text 0.5 0.1 0.2 0.3",
            "keyboard",
            "keyboard up",
            "hand 1 A 0.5 0.5 0",
            "hand 1 A 0.5 1.5 0 -",
            "hand 1 A 0.5 NaN 0 -",
            "hand 1 A 0.5 0.5 200 -",
            "hand 1 A 0.5 0.5 0 - more",
            "hand 1 A 0.5 0.5 0 - 0.1 0.2 0.3",
            "hand 1 A 0.5 0.5 0 - 0.1 0.2 0.1 0.3",
            "hand 1 A 0.5 0.5 0 - 0.1 0.2 0.3 0.4 0.5",
            "hand 1 A 0.5 0.5 0 - 0.1 0.2 1.3 0.4",
        ] {
            assert_eq!(News::parse(text), None, "{text:?}");
        }
    }
}
