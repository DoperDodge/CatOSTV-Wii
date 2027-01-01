//! Wait for several things at once (`poll`).

use std::io::{self, ErrorKind};
use std::os::fd::RawFd;
use std::time::Duration;

const POLLIN: i16 = 1;

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn poll(fds: *mut PollFd, n: std::ffi::c_ulong, timeout_ms: i32) -> i32;
}

/// Wait until one of these can be read (or is gone), at most this long;
/// which ones.
pub fn readable(fds: &[RawFd], most: Option<Duration>) -> io::Result<Vec<bool>> {
    let mut set: Vec<PollFd> = fds
        .iter()
        .map(|&fd| PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        })
        .collect();
    // Rounded up: otherwise it is asked again and again in the last
    // millisecond.
    let ms = most.map_or(-1, |t| (t.as_secs_f64() * 1000.0).ceil().min(3.6e6) as i32);
    // SAFETY: `set` is an array of `set.len()` pollfds that outlives the call.
    let r = unsafe { poll(set.as_mut_ptr(), set.len() as std::ffi::c_ulong, ms) };
    if r < 0 {
        let e = io::Error::last_os_error();
        if e.kind() != ErrorKind::Interrupted {
            return Err(e);
        }
        return Ok(vec![false; fds.len()]);
    }
    Ok(set.iter().map(|p| p.revents != 0).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    #[test]
    fn it_says_which_can_be_read_and_gives_up_in_time() {
        let (a, mut b) = UnixStream::pair().unwrap();
        let (c, d) = UnixStream::pair().unwrap();
        let both = [a.as_raw_fd(), c.as_raw_fd()];
        let start = Instant::now();
        let none = readable(&both, Some(Duration::from_millis(30))).unwrap();
        assert_eq!(none, [false, false]);
        assert!(start.elapsed() >= Duration::from_millis(30));
        b.write_all(b"x").unwrap();
        assert_eq!(readable(&both, None).unwrap(), [true, false]);
        drop(d);
        assert_eq!(readable(&both, None).unwrap(), [true, true], "gone");
    }
}
