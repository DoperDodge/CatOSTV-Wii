//! `catostv-wlfilter`, a Wayland relay between the Waydroid session and the
//! compositor that hides `zwp_idle_inhibit_manager_v1` from Android's
//! display HAL, so the HAL ↔ WindowManager lock cycle cannot form.
//! The protocol logic and the why are in `catostv_core::wlfilter`; this
//! file owns the sockets and the file-descriptor passing.
//!
//! ```text
//! catostv-wlfilter                      listen on $XDG_RUNTIME_DIR/wayland-android,
//!                                     relay each client to $XDG_RUNTIME_DIR/$WAYLAND_DISPLAY
//! catostv-wlfilter --socket PATH        listen there instead
//! catostv-wlfilter --upstream PATH      relay to that compositor socket instead
//! ```
//!
//! Runs as the TV account in the labwc session (supervised by autostart,
//! before the shell). Never exits by itself; one log line per connection.
//! Every byte goes through unchanged except the dropped announcements;
//! file descriptors (dmabuf planes, shm pools, keymaps) travel with the
//! bytes they came with.

use catostv_core::fdpass;
use catostv_core::wlfilter::{ANDROID_DISPLAY, Filter};
use std::io;
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

const USAGE: &str = "usage: catostv-wlfilter [--socket PATH] [--upstream PATH]";

fn log(msg: &str) {
    eprintln!("catostv-wlfilter: {msg}");
}

// ---- relaying ------------------------------------------------------------

#[derive(Clone, Copy)]
enum Dir {
    ToServer,
    ToClient,
}

/// Relay one direction until the source ends. Returns normally on end of
/// stream, with an error on a socket failure.
fn pump(from: &UnixStream, to: &UnixStream, filter: &Mutex<Filter>, dir: Dir) -> io::Result<()> {
    let mut buf = vec![0u8; 64 * 1024];
    // Descriptors whose bytes have not gone out yet (a message held back
    // until it is complete, or only dropped messages so far).
    let mut pending: Vec<OwnedFd> = Vec::new();
    loop {
        let (n, mut fds) = fdpass::recv(from, &mut buf)?;
        pending.append(&mut fds);
        if n == 0 {
            return Ok(());
        }
        let out = {
            let mut f = filter
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match dir {
                Dir::ToServer => {
                    f.from_client(&buf[..n]);
                    buf[..n].to_vec()
                }
                Dir::ToClient => f.from_server(&buf[..n]),
            }
        };
        if out.is_empty() {
            continue;
        }
        fdpass::send(to, &out, &pending)?;
        pending.clear();
    }
}

/// One client: connect to the compositor, relay both ways, log the result.
fn serve(client: UnixStream, upstream: &Path, id: u64) {
    let server = match UnixStream::connect(upstream) {
        Ok(s) => s,
        Err(e) => {
            log(&format!(
                "#{id}: cannot reach the compositor at {}: {e}",
                upstream.display()
            ));
            return;
        }
    };
    let client = Arc::new(client);
    let server = Arc::new(server);
    let filter = Arc::new(Mutex::new(Filter::new()));
    let up = {
        let (c, s, f) = (client.clone(), server.clone(), filter.clone());
        thread::Builder::new()
            .name(format!("wlfilter-{id}-up"))
            .spawn(move || {
                let r = pump(&c, &s, &f, Dir::ToServer);
                let _ = c.shutdown(Shutdown::Both);
                let _ = s.shutdown(Shutdown::Both);
                r
            })
    };
    let down = pump(&server, &client, &filter, Dir::ToClient);
    let _ = client.shutdown(Shutdown::Both);
    let _ = server.shutdown(Shutdown::Both);
    let up = match up {
        Ok(h) => h
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("relay thread panicked"))),
        Err(e) => Err(e),
    };
    let dropped = filter.lock().map_or(0, |f| f.dropped);
    match (down, up) {
        (Ok(()), Ok(())) => log(&format!("#{id}: closed ({dropped} announcements hidden)")),
        (Err(e), _) | (_, Err(e)) => log(&format!(
            "#{id}: ended with {e} ({dropped} announcements hidden)"
        )),
    }
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

/// Listen on `socket`, relaying every client to `upstream`. Only returns on
/// an accept error.
fn run(socket: &Path, upstream: &Path) -> io::Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(socket) {
        use std::os::unix::fs::FileTypeExt;
        if meta.file_type().is_socket() {
            // A previous instance's socket (the supervisor runs one at a
            // time); a live one would have refused the lock already.
            std::fs::remove_file(socket)?;
        }
    }
    let listener = UnixListener::bind(socket)?;
    log(&format!(
        "listening on {} → {} (hiding {})",
        socket.display(),
        upstream.display(),
        catostv_core::wlfilter::HIDDEN_GLOBALS.join(", ")
    ));
    let mut id = 0u64;
    for client in listener.incoming() {
        let client = client?;
        id += 1;
        log(&format!("#{id}: Android connected"));
        let upstream = upstream.to_path_buf();
        if let Err(e) = thread::Builder::new()
            .name(format!("wlfilter-{id}"))
            .spawn(move || serve(client, &upstream, id))
        {
            log(&format!("#{id}: cannot start a relay thread: {e}"));
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run_dir = runtime_dir();
    let mut socket = run_dir.join(ANDROID_DISPLAY);
    let mut upstream =
        run_dir.join(std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into()));
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--socket" if i + 1 < args.len() => {
                i += 1;
                socket = PathBuf::from(&args[i]);
            }
            "--upstream" if i + 1 < args.len() => {
                i += 1;
                upstream = PathBuf::from(&args[i]);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            other => {
                eprintln!("catostv-wlfilter: unknown argument {other:?}\n{USAGE}");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    if socket == upstream {
        eprintln!("catostv-wlfilter: the relay socket and the compositor socket are the same path");
        std::process::exit(2);
    }
    if let Err(e) = run(&socket, &upstream) {
        log(&format!("{}: {e}", socket.display()));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::time::Duration;

    fn msg(obj: u32, op: u16, body: &[u8]) -> Vec<u8> {
        let size = (8 + body.len()) as u32;
        let mut v = obj.to_le_bytes().to_vec();
        v.extend_from_slice(&((size << 16) | op as u32).to_le_bytes());
        v.extend_from_slice(body);
        v
    }

    fn global(registry: u32, name: u32, interface: &str) -> Vec<u8> {
        let mut body = name.to_le_bytes().to_vec();
        let len = interface.len() + 1;
        body.extend_from_slice(&(len as u32).to_le_bytes());
        body.extend_from_slice(interface.as_bytes());
        body.push(0);
        while !body.len().is_multiple_of(4) {
            body.push(0);
        }
        body.extend_from_slice(&1u32.to_le_bytes());
        msg(registry, 0, &body)
    }

    fn read_exact_timeout(s: &mut UnixStream, n: usize) -> Vec<u8> {
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut v = vec![0u8; n];
        s.read_exact(&mut v).expect("relayed bytes");
        v
    }

    /// End to end over real sockets: a fake compositor, the relay, a fake
    /// HAL. The hidden global never reaches the client; a file descriptor
    /// sent with a later message arrives and works.
    #[test]
    fn relays_both_ways_and_hides_the_global() {
        let dir =
            std::env::temp_dir().join(format!("catostv-wlfilter-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let up_path = dir.join("wayland-0");
        let relay_path = dir.join(ANDROID_DISPLAY);
        let compositor = UnixListener::bind(&up_path).unwrap();
        {
            let (relay_path, up_path) = (relay_path.clone(), up_path.clone());
            thread::spawn(move || run(&relay_path, &up_path));
        }
        // Wait for the relay to listen.
        let mut client = None;
        for _ in 0..50 {
            if let Ok(c) = UnixStream::connect(&relay_path) {
                client = Some(c);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let mut client = client.expect("relay socket");
        let (mut server, _) = compositor.accept().unwrap();

        // HAL → compositor: get_registry(2) arrives verbatim.
        let gr = msg(1, 1, &2u32.to_le_bytes());
        client.write_all(&gr).unwrap();
        assert_eq!(read_exact_timeout(&mut server, gr.len()), gr);

        // compositor → HAL: three globals in one flush; the middle one is hidden.
        let seat = global(2, 7, "wl_seat");
        let idle = global(2, 8, "zwp_idle_inhibit_manager_v1");
        let shm = global(2, 9, "wl_shm");
        let mut flush = seat.clone();
        flush.extend_from_slice(&idle);
        flush.extend_from_slice(&shm);
        server.write_all(&flush).unwrap();
        let mut want = seat.clone();
        want.extend_from_slice(&shm);
        assert_eq!(read_exact_timeout(&mut client, want.len()), want);

        // A message carrying a file descriptor (like wl_keyboard.keymap):
        // the fd must arrive with the bytes and be usable.
        let (pipe_r, mut pipe_w) = io::pipe().unwrap();
        let keymap = msg(4, 0, &[1, 0, 0, 0, 7, 0, 0, 0]);
        fdpass::send(&server, &keymap, &[&pipe_r]).unwrap();
        let mut buf = vec![0u8; 256];
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (n, mut fds) = fdpass::recv(&client, &mut buf).unwrap();
        assert_eq!(&buf[..n], &keymap[..]);
        assert_eq!(fds.len(), 1, "the keymap fd must come through");
        pipe_w.write_all(b"ok").unwrap();
        let mut got = std::fs::File::from(fds.remove(0));
        let mut two = [0u8; 2];
        got.read_exact(&mut two).unwrap();
        assert_eq!(&two, b"ok");
        drop(pipe_r);

        // Closing the compositor side ends the client's stream.
        drop(server);
        let mut rest = Vec::new();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let _ = client.read_to_end(&mut rest);
        assert!(rest.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
