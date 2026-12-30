//! A tiny std-only Wayland client: it speaks the wire protocol over the
//! compositor's socket, as much of it as [`crate::toplevel`] (windows),
//! [`crate::wlpointer`] (the Wii Remote's pointer) and [`crate::idle`] (is
//! somebody there) need.
//!
//! Wire format (wayland.freedesktop.org, "Wire Format"): each message is
//! `object id: u32`, `size << 16 | opcode: u32`, then arguments; `int`,
//! `uint`, `fixed`, `object` and `new_id` are 32-bit, a string is its length
//! including the NUL then the bytes padded to 4, an array is its byte length
//! then the bytes padded to 4. Little-endian on all CatosTV targets.

use crate::error::{Error, Result};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// Every connection starts with this object …
pub(crate) const DISPLAY: u32 = 1;
/// … and ours ask for the registry first.
pub(crate) const REGISTRY: u32 = 2;

pub(crate) enum Arg<'a> {
    U(u32),
    I(i32),
    S(&'a str),
}

/// A message from the compositor: object, opcode, arguments.
pub(crate) type Message = (u32, u16, Vec<u8>);

pub(crate) struct Conn {
    s: UnixStream,
    buf: Vec<u8>,
    next_id: u32,
}

pub(crate) fn rd_u32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4)
        .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
}

/// A string argument at `*at`; advances `*at`.
pub(crate) fn rd_str(b: &[u8], at: &mut usize) -> Option<String> {
    let len = rd_u32(b, *at)? as usize;
    *at += 4;
    if len == 0 {
        return Some(String::new());
    }
    let s = b.get(*at..*at + len - 1)?;
    *at += len.div_ceil(4) * 4;
    Some(String::from_utf8_lossy(s).into_owned())
}

/// An array of u32 at `*at`; advances `*at`.
pub(crate) fn rd_u32_array(b: &[u8], at: &mut usize) -> Option<Vec<u32>> {
    let len = rd_u32(b, *at)? as usize;
    *at += 4;
    let data = b.get(*at..*at + len)?;
    *at += len.div_ceil(4) * 4;
    Some(
        data.as_chunks::<4>()
            .0
            .iter()
            .map(|&c| u32::from_le_bytes(c))
            .collect(),
    )
}

pub(crate) fn encode(obj: u32, op: u16, args: &[Arg]) -> Vec<u8> {
    let mut body = Vec::new();
    for a in args {
        match a {
            Arg::U(v) => body.extend_from_slice(&v.to_le_bytes()),
            Arg::I(v) => body.extend_from_slice(&v.to_le_bytes()),
            Arg::S(s) => {
                let len = s.len() as u32 + 1;
                body.extend_from_slice(&len.to_le_bytes());
                body.extend_from_slice(s.as_bytes());
                body.push(0);
                while body.len() % 4 != 0 {
                    body.push(0);
                }
            }
        }
    }
    let size = (8 + body.len()) as u32;
    let mut msg = Vec::with_capacity(size as usize);
    msg.extend_from_slice(&obj.to_le_bytes());
    msg.extend_from_slice(&((size << 16) | op as u32).to_le_bytes());
    msg.extend_from_slice(&body);
    msg
}

fn failed(e: &std::io::Error) -> Error {
    Error::msg(format!("compositor connection: {e}"))
}

fn closed() -> Error {
    Error::msg("the compositor closed the connection")
}

impl Conn {
    pub(crate) fn new(s: UnixStream) -> Self {
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
        Self {
            s,
            buf: Vec::new(),
            next_id: REGISTRY + 1,
        }
    }

    pub(crate) fn send(&mut self, obj: u32, op: u16, args: &[Arg]) -> Result<()> {
        self.write(&encode(obj, op, args))
    }

    /// Messages from [`encode`], in one go. After an error the connection
    /// cannot be used any more (a message may have been cut off).
    pub(crate) fn write(&mut self, messages: &[u8]) -> Result<()> {
        self.s.write_all(messages).map_err(|e| failed(&e))
    }

    pub(crate) fn as_fd(&self) -> BorrowedFd<'_> {
        self.s.as_fd()
    }

    /// Give up on a compositor that does not read or answer for this long.
    pub(crate) fn set_timeout(&mut self, timeout: Duration) {
        let _ = self.s.set_write_timeout(Some(timeout));
        let _ = self.s.set_read_timeout(Some(timeout));
    }

    /// The next message comes when it comes.
    pub(crate) fn wait_for_ever(&mut self) {
        let _ = self.s.set_read_timeout(None);
    }

    /// Take one of the registry's globals; its object.
    pub(crate) fn bind(&mut self, global: u32, interface: &str, version: u32) -> Result<u32> {
        let id = self.new_id();
        self.send(
            REGISTRY,
            0,
            &[
                Arg::U(global),
                Arg::S(interface),
                Arg::U(version),
                Arg::U(id),
            ],
        )?;
        Ok(id)
    }

    pub(crate) fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// The next message that is here already.
    fn take(&mut self) -> Result<Option<Message>> {
        if self.buf.len() < 8 {
            return Ok(None);
        }
        let obj = rd_u32(&self.buf, 0).unwrap_or(0);
        let word = rd_u32(&self.buf, 4).unwrap_or(0);
        let size = (word >> 16) as usize;
        if size < 8 {
            return Err(Error::msg("bad message from the compositor"));
        }
        if self.buf.len() < size {
            return Ok(None);
        }
        let args = self.buf[8..size].to_vec();
        self.buf.drain(..size);
        let op = (word & 0xffff) as u16;
        if obj == DISPLAY && op == 0 {
            let mut at = 8;
            let msg = rd_str(&args, &mut at).unwrap_or_default();
            return Err(Error::msg(format!("compositor error: {msg}")));
        }
        Ok(Some((obj, op, args)))
    }

    /// Next message, waiting for it.
    pub(crate) fn read_msg(&mut self) -> Result<Message> {
        loop {
            if let Some(m) = self.take()? {
                return Ok(m);
            }
            let mut chunk = [0u8; 4096];
            let n = self.s.read(&mut chunk).map_err(|e| failed(&e))?;
            if n == 0 {
                return Err(closed());
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    /// Every message that has arrived, without waiting for more.
    pub(crate) fn pending(&mut self) -> Result<Vec<Message>> {
        self.s.set_nonblocking(true).map_err(|e| failed(&e))?;
        let mut chunk = [0u8; 4096];
        let end = loop {
            match self.s.read(&mut chunk) {
                Ok(0) => break Err(closed()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break Ok(()),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => break Err(failed(&e)),
            }
        };
        self.s.set_nonblocking(false).map_err(|e| failed(&e))?;
        end?;
        let mut all = Vec::new();
        while let Some(m) = self.take()? {
            all.push(m);
        }
        Ok(all)
    }

    /// `wl_display.sync`, then hand every message to `on` until the
    /// callback fires.
    pub(crate) fn roundtrip(&mut self, mut on: impl FnMut(u32, u16, &[u8])) -> Result<()> {
        let cb = self.new_id();
        self.send(DISPLAY, 0, &[Arg::U(cb)])?;
        loop {
            let (obj, op, args) = self.read_msg()?;
            if obj == cb && op == 0 {
                return Ok(());
            }
            on(obj, op, &args);
        }
    }
}

/// The compositor socket of this session (`$WAYLAND_DISPLAY`, relative to
/// `$XDG_RUNTIME_DIR`; default `wayland-0`).
pub fn socket_path() -> Option<PathBuf> {
    let name = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
    let p = PathBuf::from(&name);
    if p.is_absolute() {
        return Some(p);
    }
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(name))
}

pub(crate) fn connect() -> Result<UnixStream> {
    let p = socket_path().ok_or_else(|| Error::msg("XDG_RUNTIME_DIR is not set"))?;
    UnixStream::connect(&p).map_err(|e| Error::msg(format!("{}: {e}", p.display())))
}

/// The time an event carries: the monotonic clock in milliseconds, which is
/// what the compositor's own events have. The protocol asks for no certain
/// clock, but Firefox relies on this one and tells websites, and those made
/// with Vue 2 ignore a click that seems older than what it hits.
pub(crate) fn now() -> u32 {
    const CLOCK_MONOTONIC: i32 = 1;
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut [i64; 2]) -> i32;
    }
    // struct timespec: seconds, nanoseconds.
    let mut time = [0i64; 2];
    // SAFETY: the kernel writes one timespec, all of `time`.
    unsafe { clock_gettime(CLOCK_MONOTONIC, &mut time) };
    (time[0] * 1000 + time[1] / 1_000_000) as u32
}

/// The compositor that runs now.
pub(crate) fn compositor_pid() -> Option<i32> {
    listener(&connect().ok()?)
}

/// The process that listens at the socket `s` is connected to.
fn listener(s: &UnixStream) -> Option<i32> {
    use std::os::fd::AsRawFd;
    const SOL_SOCKET: i32 = 1;
    const SO_PEERCRED: i32 = 17;
    unsafe extern "C" {
        fn getsockopt(fd: i32, level: i32, name: i32, value: *mut i32, len: *mut u32) -> i32;
    }
    // struct ucred: process, user, group.
    let mut who = [0i32; 3];
    let mut len = size_of_val(&who) as u32;
    // SAFETY: the kernel writes at most `len` bytes, all of `who`.
    let r = unsafe {
        getsockopt(
            s.as_raw_fd(),
            SOL_SOCKET,
            SO_PEERCRED,
            who.as_mut_ptr(),
            &mut len,
        )
    };
    (r == 0 && who[0] > 0).then_some(who[0])
}

/// The other end of a socket pair, for tests: a scripted compositor.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;

    pub(crate) struct Fake {
        pub(crate) s: UnixStream,
        buf: Vec<u8>,
        /// Of what the client took last.
        pub(crate) version: u32,
    }

    pub(crate) fn pair() -> (UnixStream, Fake) {
        let (a, b) = UnixStream::pair().unwrap();
        (
            a,
            Fake {
                s: b,
                buf: Vec::new(),
                version: 0,
            },
        )
    }

    impl Fake {
        pub(crate) fn read(&mut self) -> Message {
            loop {
                if self.buf.len() >= 8 {
                    let size = (rd_u32(&self.buf, 4).unwrap() >> 16) as usize;
                    if self.buf.len() >= size {
                        let obj = rd_u32(&self.buf, 0).unwrap();
                        let op = (rd_u32(&self.buf, 4).unwrap() & 0xffff) as u16;
                        let args = self.buf[8..size].to_vec();
                        self.buf.drain(..size);
                        return (obj, op, args);
                    }
                }
                let mut c = [0u8; 1024];
                let n = self.s.read(&mut c).unwrap();
                assert!(n > 0, "client hung up");
                self.buf.extend_from_slice(&c[..n]);
            }
        }

        pub(crate) fn send(&mut self, obj: u32, op: u16, args: &[Arg]) {
            self.s.write_all(&encode(obj, op, args)).unwrap();
        }

        pub(crate) fn send_array(&mut self, obj: u32, op: u16, vals: &[u32]) {
            let mut body = ((vals.len() * 4) as u32).to_le_bytes().to_vec();
            for v in vals {
                body.extend_from_slice(&v.to_le_bytes());
            }
            let mut m = obj.to_le_bytes().to_vec();
            m.extend_from_slice(&((((8 + body.len()) as u32) << 16) | op as u32).to_le_bytes());
            m.extend_from_slice(&body);
            self.s.write_all(&m).unwrap();
        }

        /// The client takes this global; its object.
        pub(crate) fn bound(&mut self, global: u32, interface: &str) -> u32 {
            let (obj, op, args) = self.read();
            assert_eq!((obj, op), (REGISTRY, 0));
            assert_eq!(rd_u32(&args, 0), Some(global));
            let mut at = 4;
            assert_eq!(rd_str(&args, &mut at).as_deref(), Some(interface));
            self.version = rd_u32(&args, at).unwrap();
            rd_u32(&args, at + 4).unwrap()
        }

        /// Answer a `wl_display.sync` that is next.
        pub(crate) fn sync(&mut self) {
            let (obj, op, args) = self.read();
            assert_eq!((obj, op), (DISPLAY, 0), "a sync");
            self.send(rd_u32(&args, 0).unwrap(), 0, &[Arg::U(1)]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn messages_that_arrived_are_read_without_waiting() {
        let (a, mut fake) = fake::pair();
        let mut c = Conn::new(a);
        assert!(c.pending().unwrap().is_empty());
        fake.send(7, 1, &[Arg::I(-5), Arg::S("HDMI-A-1")]);
        // The second one is cut in half.
        let second = encode(8, 2, &[Arg::U(9)]);
        fake.s.write_all(&second[..6]).unwrap();
        let got = c.pending().unwrap();
        assert_eq!(got.len(), 1);
        let (obj, op, args) = &got[0];
        assert_eq!((*obj, *op), (7, 1));
        assert_eq!(rd_u32(args, 0), Some(-5i32 as u32));
        assert_eq!(rd_str(args, &mut 4).as_deref(), Some("HDMI-A-1"));
        fake.s.write_all(&second[6..]).unwrap();
        assert_eq!(c.pending().unwrap()[0].0, 8);
        // It still waits when asked to.
        fake.send(5, 0, &[]);
        assert_eq!(c.read_msg().unwrap().0, 5);
        drop(fake);
        assert!(c.pending().is_err(), "the compositor is gone");
    }

    #[test]
    fn the_clock_counts_milliseconds() {
        let start = Instant::now();
        let was = now();
        std::thread::sleep(Duration::from_millis(30));
        let passed = now().wrapping_sub(was);
        let at_most = start.elapsed().as_millis() as u32 + 1;
        assert!((29..=at_most).contains(&passed), "{passed} {at_most}");
    }

    #[test]
    fn who_listens_is_known() {
        let dir = crate::testutil::TempDir::new("wayland-listener");
        let path = dir.path().join("wayland-0");
        let _listens = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let s = UnixStream::connect(&path).unwrap();
        assert_eq!(listener(&s), Some(std::process::id() as i32));
    }

    #[test]
    fn a_protocol_error_is_an_error() {
        let (a, mut fake) = fake::pair();
        let mut c = Conn::new(a);
        fake.send(
            DISPLAY,
            0,
            &[Arg::U(4), Arg::U(1), Arg::S("invalid object")],
        );
        let e = c.pending().unwrap_err().to_string();
        assert!(e.contains("invalid object"), "{e}");
        fake.s.write_all(&[0; 8]).unwrap();
        assert!(c.pending().is_err(), "a size below the header");
    }
}
