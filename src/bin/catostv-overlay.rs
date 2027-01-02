//! `catostv-overlay`: the Wii Remotes' hands, over every app and over Home,
//! and the on-screen keyboard of websites and apps.
//!
//! Runs as the TV account in the compositor's session (supervised by
//! labwc's `autostart`) and listens to `catostv-inputd` and the shell
//! (`$XDG_RUNTIME_DIR/catostv-overlay.sock`, see `catostv_core::hands`). It
//! ends when the compositor does.

use catostv::overlay::{Stage, connect};
use catostv_core::hands::{News, socket_path};
use catostv_core::{Result, wait};
use std::io::ErrorKind;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixDatagram;
use std::process::ExitCode;
use std::time::{Duration, Instant};

fn listen() -> Result<UnixDatagram> {
    let path = socket_path();
    // Left behind by one that did not end in order.
    let _ = std::fs::remove_file(&path);
    let socket = UnixDatagram::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn run(mut stage: Stage, socket: &UnixDatagram) -> Result<()> {
    let start = Instant::now();
    let mut buf = [0u8; 4096];
    loop {
        // (Files that are not there: none has the number -1.)
        let [pictures, texts] = stage.fds().map(|fd| fd.map_or(-1, |fd| fd.as_raw_fd()));
        let fds = [socket.as_raw_fd(), pictures, texts];
        let rest = stage
            .rest(start.elapsed().as_secs_f64())
            .and_then(|s| Duration::try_from_secs_f64(s).ok());
        let ready = wait::readable(&fds, rest)?;
        let now = start.elapsed().as_secs_f64();
        // First what somebody pressed, then what came of it.
        if ready[0] {
            loop {
                match socket.recv(&mut buf) {
                    Ok(n) => {
                        let text = std::str::from_utf8(&buf[..n]).ok();
                        if let Some(news) = text.and_then(News::parse) {
                            stage.tell(news, now)?;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
        if ready[1] {
            stage.follow(now)?;
        }
        if ready[2] {
            stage.hear(now)?;
        }
        stage.update(now)?;
    }
}

fn main() -> ExitCode {
    // First the compositor: without it nobody has to be told that there is
    // somebody who listens.
    let end = connect().and_then(|stage| run(stage, &listen()?));
    let _ = std::fs::remove_file(socket_path());
    match end {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("catostv-overlay: {e}");
            ExitCode::FAILURE
        }
    }
}
