//! Is somebody there? The compositor tells of a quiet while, and of the first
//! key, click or movement after it (`ext_idle_notifier_v1`; labwc implements it).
//!
//! Why: swayidle lights a dark display (labwc's autostart), but it goes by
//! whether the TV is idle, and every player keeps the TV from being that while
//! it plays, also behind CatosTV. With a cast or music from Files on and the
//! display off no key would light it. Input alone can be asked for since
//! version 2.

use crate::error::{Error, Result};
use crate::wayland::{Arg, Conn, DISPLAY, REGISTRY, connect, rd_str, rd_u32};
use std::os::unix::net::UnixStream;

const NOTIFIER: &str = "ext_idle_notifier_v1";

/// A quiet while: as long as swayidle's.
const QUIET_MS: u32 = 2000;

pub struct Input {
    conn: Conn,
    notification: u32,
}

impl Input {
    /// The input of this session.
    pub fn connect() -> Result<Self> {
        Self::on(connect()?)
    }

    pub fn on(s: UnixStream) -> Result<Self> {
        let mut conn = Conn::new(s);
        conn.send(DISPLAY, 1, &[Arg::U(REGISTRY)])?;
        let (mut seat, mut notifier) = (None, None);
        conn.roundtrip(|obj, op, args| {
            if (obj, op) == (REGISTRY, 0) {
                let mut at = 4;
                let global = rd_u32(args, 0).unwrap_or(0);
                let interface = rd_str(args, &mut at).unwrap_or_default();
                let version = rd_u32(args, at).unwrap_or(1);
                match interface.as_str() {
                    "wl_seat" => seat = seat.or(Some(global)),
                    NOTIFIER if version >= 2 => notifier = Some(global),
                    _ => {}
                }
            }
        })?;
        let (Some(seat), Some(notifier)) = (seat, notifier) else {
            return Err(Error::msg(format!(
                "the compositor does not tell of input ({NOTIFIER}, version 2)"
            )));
        };
        let seat = conn.bind(seat, "wl_seat", 1)?;
        let notifier = conn.bind(notifier, NOTIFIER, 2)?;
        let notification = conn.new_id();
        // get_input_idle_notification(id, timeout, seat)
        conn.send(
            notifier,
            2,
            &[Arg::U(notification), Arg::U(QUIET_MS), Arg::U(seat)],
        )?;
        conn.wait_for_ever();
        Ok(Self { conn, notification })
    }

    /// Wait until somebody is back (`true`), or has touched nothing for a while.
    pub fn wait_for_change(&mut self) -> Result<bool> {
        loop {
            let (obj, op, _) = self.conn.read_msg()?;
            // 0 is `idled`, 1 is `resumed`.
            if obj == self.notification && op < 2 {
                return Ok(op == 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wayland::fake::{Fake, pair};

    /// A compositor with this version of the notifier.
    fn welcome(tv: &mut Fake, version: u32) {
        assert_eq!(tv.read().0, DISPLAY); // get_registry
        let (_, _, sync) = tv.read();
        for (n, name, version) in [
            (3, "wl_compositor", 6),
            (7, "wl_seat", 9),
            (8, "wl_seat", 9),
            (9, NOTIFIER, version),
        ] {
            tv.send(REGISTRY, 0, &[Arg::U(n), Arg::S(name), Arg::U(version)]);
        }
        tv.send(rd_u32(&sync, 0).unwrap(), 0, &[Arg::U(1)]);
    }

    #[test]
    fn somebody_is_back_with_the_first_input_after_a_quiet_while() {
        let (s, mut tv) = pair();
        let socket = s.try_clone().unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut input = Input::on(s).unwrap();
            while let Ok(somebody) = input.wait_for_change() {
                tell.send(somebody).unwrap();
            }
        });
        welcome(&mut tv, 2);
        let seat = tv.bound(7, "wl_seat");
        let notifier = tv.bound(9, NOTIFIER);
        assert_eq!(tv.version, 2, "the first with this request");
        let (obj, op, args) = tv.read();
        assert_eq!((obj, op), (notifier, 2), "input alone, not the TV's rest");
        let id = rd_u32(&args, 0).unwrap();
        assert_eq!(rd_u32(&args, 4), Some(QUIET_MS));
        assert_eq!(rd_u32(&args, 8), Some(seat));
        // `wl_display.delete_id`, after every sync: a 1 too, but not ours.
        tv.send(DISPLAY, 1, &[Arg::U(3)]);
        let soon = std::time::Duration::from_millis(50);
        assert!(told.recv_timeout(soon).is_err());
        for _ in 0..2 {
            tv.send(id, 0, &[]);
            assert_eq!(told.recv_timeout(20 * soon), Ok(false), "nobody there");
            tv.send(id, 1, &[]);
            assert_eq!(told.recv_timeout(20 * soon), Ok(true));
        }
        // Nobody may come for a day.
        assert_eq!(socket.read_timeout().unwrap(), None);
        // The compositor ends.
        tv.s.shutdown(std::net::Shutdown::Both).unwrap();
        assert_eq!(
            told.recv_timeout(20 * soon),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_compositor_that_cannot_tell_is_reported() {
        let (s, mut tv) = pair();
        let t = std::thread::spawn(move || Input::on(s).err().map(|e| e.to_string()));
        welcome(&mut tv, 1);
        assert!(t.join().unwrap().unwrap().contains(NOTIFIER));
    }
}
