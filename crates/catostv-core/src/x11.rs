//! The arrow of X11 programs (Steam, many games). They draw the pointer
//! themselves and know nothing of the compositor's cursor theme, so that
//! there would be an arrow under the Wii hand. The X server has a request to
//! hide it, for everybody and for as long as the program that asked stays
//! connected ([`Hidden`]): it cannot be left behind.
//!
//! Just enough of the X11 protocol for that, without a library.

use crate::error::{Error, Result};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_millis(500);

const QUERY_EXTENSION: u8 = 98;
const GET_INPUT_FOCUS: u8 = 43;
/// Requests of the XFIXES extension (version 4 and later).
const FIXES_VERSION: u8 = 0;
const FIXES_HIDE_CURSOR: u8 = 29;

/// No X11 program shows a pointer while this exists.
pub struct Hidden {
    _conn: UnixStream,
}

/// The X server's process runs. (The compositor starts it with the first
/// program that connects, and ends it after the last one: asking it for
/// something would do that, too.)
pub fn is_running(proc: &Path) -> bool {
    let Ok(all) = std::fs::read_dir(proc) else {
        return false;
    };
    all.flatten().any(|e| {
        let name = e.file_name();
        name.as_encoded_bytes().iter().all(u8::is_ascii_digit)
            && std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "Xwayland")
    })
}

/// The socket of a local display: `:0`, `:1.0`.
fn socket(display: &str) -> Option<PathBuf> {
    let n = display.strip_prefix(':')?.split('.').next()?;
    let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| PathBuf::from(format!("/tmp/.X11-unix/X{n}")))
}

/// Hide the pointer of this session's X server.
pub fn hide_pointer() -> Result<Hidden> {
    let display = std::env::var("DISPLAY").unwrap_or_default();
    let path = socket(&display).ok_or_else(|| Error::msg("no X11 display"))?;
    hide_on(UnixStream::connect(path)?)
}

fn hide_on(mut s: UnixStream) -> Result<Hidden> {
    s.set_read_timeout(Some(TIMEOUT))?;
    s.set_write_timeout(Some(TIMEOUT))?;
    // Little endian, protocol 11.0, no authorisation.
    s.write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
    let mut head = [0u8; 8];
    s.read_exact(&mut head)?;
    let mut about = vec![0u8; 4 * usize::from(u16::from_le_bytes([head[6], head[7]]))];
    s.read_exact(&mut about)?;
    if head[0] != 1 {
        return Err(Error::msg("the X server lets nobody in"));
    }
    let root = root_window(&about).ok_or_else(|| Error::msg("an X server without a screen"))?;

    let name = b"XFIXES";
    let mut ask = vec![QUERY_EXTENSION, 0, 4, 0, name.len() as u8, 0, 0, 0];
    ask.extend(name);
    ask.extend([0, 0]);
    let answer = request(&mut s, &ask)?;
    let fixes = (answer[8] != 0).then_some(answer[9]);
    let fixes = fixes.ok_or_else(|| Error::msg("an X server without XFIXES"))?;
    let version = request(
        &mut s,
        &[fixes, FIXES_VERSION, 3, 0, 4, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if u32::from_le_bytes([version[8], version[9], version[10], version[11]]) < 4 {
        return Err(Error::msg("an X server that cannot hide its pointer"));
    }
    let mut hide = vec![fixes, FIXES_HIDE_CURSOR, 2, 0];
    hide.extend(root.to_le_bytes());
    // It only answers if that went wrong; this one it always does.
    hide.extend([GET_INPUT_FOCUS, 0, 1, 0]);
    request(&mut s, &hide)?;
    Ok(Hidden { _conn: s })
}

/// The first screen's root window, in what the server says about itself.
fn root_window(about: &[u8]) -> Option<u32> {
    let vendor = usize::from(u16::from_le_bytes([*about.get(16)?, *about.get(17)?]));
    let (screens, formats) = (*about.get(20)?, usize::from(*about.get(21)?));
    let at = 32 + vendor.next_multiple_of(4) + 8 * formats;
    let root = about.get(at..at + 4)?;
    (screens > 0).then(|| u32::from_le_bytes([root[0], root[1], root[2], root[3]]))
}

/// Ask for something that is answered with 32 bytes.
fn request(s: &mut UnixStream, bytes: &[u8]) -> Result<[u8; 32]> {
    s.write_all(bytes)?;
    loop {
        let mut answer = [0u8; 32];
        s.read_exact(&mut answer)?;
        match answer[0] {
            1 => return Ok(answer),
            0 => {
                let code = answer[1];
                return Err(Error::msg(format!("the X server says error {code}")));
            }
            // An event nobody asked for.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::thread;

    /// An X server that knows what is asked here, and what it was asked.
    fn server(fixes: u8, version: u8, error: u8) -> (UnixStream, thread::JoinHandle<Vec<Vec<u8>>>) {
        let (ours, mut s) = UnixStream::pair().unwrap();
        let run = thread::spawn(move || {
            let mut asked = Vec::new();
            let mut hello = [0u8; 12];
            s.read_exact(&mut hello).unwrap();
            asked.push(hello.to_vec());
            // Vendor "CatosTV" (padded), two formats, one screen.
            let mut about = vec![0u8; 32 + 8 + 16 + 40];
            (about[16], about[20], about[21]) = (7, 1, 2);
            about[56..60].copy_from_slice(&0x4a5u32.to_le_bytes());
            let mut head = vec![1, 0, 11, 0, 0, 0];
            head.extend((about.len() as u16 / 4).to_le_bytes());
            s.write_all(&head).unwrap();
            s.write_all(&about).unwrap();
            let mut head = [0u8; 4];
            while s.read_exact(&mut head).is_ok() {
                let len = 4 * usize::from(u16::from_le_bytes([head[2], head[3]]));
                let mut rest = vec![0u8; len - 4];
                s.read_exact(&mut rest).unwrap();
                asked.push([&head[..], &rest].concat());
                let mut answer = vec![0u8; 32];
                answer[0] = 1;
                match (head[0], head[1]) {
                    (QUERY_EXTENSION, _) => (answer[8], answer[9]) = (u8::from(fixes > 0), fixes),
                    (f, FIXES_VERSION) if f == fixes => answer[8] = version,
                    (f, _) if f == fixes && error == 0 => answer.clear(),
                    (f, _) if f == fixes => (answer[0], answer[1]) = (0, error),
                    // An event comes first.
                    _ => answer.splice(..0, [34; 32]).for_each(drop),
                }
                // Whoever was told of an error may have hung up already.
                if s.write_all(&answer).is_err() {
                    break;
                }
            }
            asked
        });
        (ours, run)
    }

    #[test]
    fn the_pointer_is_hidden_as_long_as_somebody_is_there() {
        let (ours, run) = server(138, 5, 0);
        let hidden = hide_on(ours).unwrap();
        thread::sleep(Duration::from_millis(20));
        assert!(!run.is_finished(), "the connection stays");
        drop(hidden);
        let asked = run.join().unwrap();
        assert_eq!(asked[0][..4], [b'l', 0, 11, 0]);
        assert_eq!(asked[1][8..14], *b"XFIXES");
        // Hide it on the root window.
        assert_eq!(asked[3], [138, 29, 2, 0, 0xa5, 4, 0, 0]);
    }

    #[test]
    fn a_server_that_cannot_says_so() {
        for (fixes, version, error) in [(0, 0, 0), (138, 3, 0), (138, 5, 3)] {
            let (ours, run) = server(fixes, version, error);
            assert!(hide_on(ours).is_err(), "{fixes} {version} {error}");
            run.join().unwrap();
        }
        // One that closes the door at once.
        let (ours, theirs) = UnixStream::pair().unwrap();
        drop(theirs);
        assert!(hide_on(ours).is_err());
    }

    #[test]
    fn local_displays_have_a_socket() {
        let path = |d| socket(d).map(|p| p.display().to_string());
        assert_eq!(path(":0"), Some("/tmp/.X11-unix/X0".into()));
        assert_eq!(path(":12.0"), Some("/tmp/.X11-unix/X12".into()));
        for other in ["", ":", "tv:0", ":x", ":0/../../x"] {
            assert_eq!(path(other), None, "{other:?}");
        }
    }

    #[test]
    fn the_server_is_found_among_the_processes() {
        let dir = TempDir::new("x11-proc");
        let proc = |pid: &str, name: &str| {
            std::fs::create_dir_all(dir.path().join(pid)).unwrap();
            std::fs::write(dir.path().join(pid).join("comm"), format!("{name}\n")).unwrap();
        };
        proc("1", "systemd");
        proc("self", "Xwayland");
        assert!(!is_running(dir.path()));
        proc("77", "Xwayland");
        assert!(is_running(dir.path()));
        assert!(!is_running(&dir.path().join("nothing")));
    }
}
