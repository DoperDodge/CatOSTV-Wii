//! What `catostv-overlay` is told. By `catostv-inputd`: where each Wii Remote's
//! hand is and how it looks. One datagram is the whole state of a hand, so
//! one that gets lost is made up for by the next; while a hand is shown it is
//! told again at least every [`AGAIN`], and a hand nobody speaks of for
//! [`FORGOTTEN`] goes by itself (the service ended). By the shell: whether there
//! is something to press under the hand on its pages.

use crate::ipc;
use crate::wiimote::seat::Id;
use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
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

/// One message.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Hand(Hand),
    Gone(Id),
    /// The hand that leads is on something to press, or on nothing.
    On(bool),
}

impl News {
    pub fn encode(&self) -> String {
        match self {
            Self::Gone(id) => format!("gone {id}"),
            Self::On(something) => format!("on {}", u8::from(*something)),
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
                let frame: String = (h.frame.iter().flatten())
                    .map(|side| format!(" {side:.4}"))
                    .collect();
                format!(
                    "hand {} {display} {:.5} {:.5} {} {how}{frame}",
                    h.id, h.x, h.y, h.roll
                )
            }
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut words = text.split_ascii_whitespace();
        let kind = words.next()?;
        // Whose hand, mostly.
        let id: Id = words.next()?.parse().ok()?;
        let share = |w: &str| w.parse().ok().filter(|v| (0.0..=1.0).contains(v));
        let news = match kind {
            "gone" => Self::Gone(id),
            "on" if id < 2 => Self::On(id == 1),
            "hand" => {
                let display = words.next()?;
                let (x, y) = (share(words.next()?)?, share(words.next()?)?);
                let roll = words.next()?.parse().ok()?;
                let how = words.next()?;
                let sides: Vec<f64> = words.by_ref().map(share).collect::<Option<_>>()?;
                let frame = match sides[..] {
                    [] => None,
                    [l, t, r, b] if l < r && t < b => Some([l, t, r, b]),
                    _ => return None,
                };
                Self::Hand(Hand {
                    id,
                    display: if display == "-" { "" } else { display }.into(),
                    x,
                    y,
                    roll: Some(roll).filter(|r| (-180..=180).contains(r))?,
                    pressed: how.contains('p'),
                    holds: how.contains('h'),
                    opens: how.contains('o'),
                    frame,
                })
            }
            _ => return None,
        };
        words.next().is_none().then_some(news)
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
