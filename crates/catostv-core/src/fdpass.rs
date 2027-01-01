//! Bytes with file descriptors over a Unix socket (`SCM_RIGHTS`): the way
//! Wayland hands over pictures and key maps, and the memory they are in. For
//! [`crate::wayland`] and the relay `catostv-wlfilter`.
//!
//! x86_64 Linux, glibc layout.

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;

mod ffi {
    use std::ffi::c_void;

    #[repr(C)]
    pub struct iovec {
        pub iov_base: *mut c_void,
        pub iov_len: usize,
    }

    #[repr(C)]
    pub struct msghdr {
        pub msg_name: *mut c_void,
        pub msg_namelen: u32,
        pub msg_iov: *mut iovec,
        pub msg_iovlen: usize,
        pub msg_control: *mut c_void,
        pub msg_controllen: usize,
        pub msg_flags: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct cmsghdr {
        pub cmsg_len: usize,
        pub cmsg_level: i32,
        pub cmsg_type: i32,
    }

    unsafe extern "C" {
        pub fn sendmsg(fd: i32, msg: *const msghdr, flags: i32) -> isize;
        pub fn recvmsg(fd: i32, msg: *mut msghdr, flags: i32) -> isize;
    }
}

const SOL_SOCKET: i32 = 1;
const SCM_RIGHTS: i32 = 1;
const MSG_CTRUNC: i32 = 0x08;
const MSG_NOSIGNAL: i32 = 0x4000;
const MSG_CMSG_CLOEXEC: i32 = 0x4000_0000;
const CMSG_HDR: usize = std::mem::size_of::<ffi::cmsghdr>();
/// Linux's SCM_MAX_FD; libwayland sends at most 28 per flush.
const MAX_FDS: usize = 253;

const fn cmsg_align(n: usize) -> usize {
    (n + 7) & !7
}

/// One `recvmsg`: bytes read into `buf` and the file descriptors that came
/// with them (close-on-exec). `Ok((0, _))` is end of stream.
pub fn recv(s: &UnixStream, buf: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
    let mut iov = ffi::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    // u64 storage keeps the control buffer 8-byte aligned.
    let mut control = [0u64; cmsg_align(CMSG_HDR + MAX_FDS * 4) / 8];
    let mut msg = ffi::msghdr {
        msg_name: std::ptr::null_mut(),
        msg_namelen: 0,
        msg_iov: &mut iov,
        msg_iovlen: 1,
        msg_control: control.as_mut_ptr().cast(),
        msg_controllen: std::mem::size_of_val(&control),
        msg_flags: 0,
    };
    let n = loop {
        // SAFETY: `msg` points at a valid header whose iov and control
        // buffers live for the call; the kernel writes within their lengths.
        let r = unsafe { ffi::recvmsg(s.as_raw_fd(), &mut msg, MSG_CMSG_CLOEXEC) };
        if r < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        break r as usize;
    };
    let mut fds = Vec::new();
    let base = control.as_ptr().cast::<u8>();
    let used = msg.msg_controllen.min(std::mem::size_of_val(&control));
    let mut off = 0;
    while off + CMSG_HDR <= used {
        // SAFETY: `off + CMSG_HDR <= used <= size of control`; unaligned
        // reads need no alignment.
        let hdr = unsafe { std::ptr::read_unaligned(base.add(off).cast::<ffi::cmsghdr>()) };
        if hdr.cmsg_len < CMSG_HDR || off + hdr.cmsg_len > used {
            break;
        }
        if hdr.cmsg_level == SOL_SOCKET && hdr.cmsg_type == SCM_RIGHTS {
            let count = (hdr.cmsg_len - CMSG_HDR) / 4;
            for i in 0..count {
                // SAFETY: within `cmsg_len`, which is within `used`; the
                // kernel has just made this descriptor for us alone.
                fds.push(unsafe {
                    OwnedFd::from_raw_fd(std::ptr::read_unaligned(
                        base.add(off + CMSG_HDR + 4 * i).cast::<i32>(),
                    ))
                });
            }
        }
        off += cmsg_align(hdr.cmsg_len);
    }
    if msg.msg_flags & MSG_CTRUNC != 0 {
        return Err(io::Error::other(
            "control data truncated: file descriptors lost",
        ));
    }
    Ok((n, fds))
}

/// Write all of `data`; `fds` ride along with the first bytes (the kernel
/// attaches them there, which is where libwayland expects them). `data`
/// must not be empty when `fds` is not.
pub fn send(s: &UnixStream, data: &[u8], fds: &[impl AsFd]) -> io::Result<()> {
    debug_assert!(!data.is_empty() || fds.is_empty());
    if fds.len() > MAX_FDS {
        return Err(io::Error::other("too many file descriptors in one message"));
    }
    let mut control = [0u64; cmsg_align(CMSG_HDR + MAX_FDS * 4) / 8];
    let mut sent = 0;
    let mut first = true;
    while sent < data.len() {
        let mut iov = ffi::iovec {
            iov_base: data[sent..].as_ptr().cast_mut().cast(),
            iov_len: data.len() - sent,
        };
        let mut msg = ffi::msghdr {
            msg_name: std::ptr::null_mut(),
            msg_namelen: 0,
            msg_iov: &mut iov,
            msg_iovlen: 1,
            msg_control: std::ptr::null_mut(),
            msg_controllen: 0,
            msg_flags: 0,
        };
        if first && !fds.is_empty() {
            let hdr = ffi::cmsghdr {
                cmsg_len: CMSG_HDR + 4 * fds.len(),
                cmsg_level: SOL_SOCKET,
                cmsg_type: SCM_RIGHTS,
            };
            let base = control.as_mut_ptr().cast::<u8>();
            // SAFETY: the control buffer holds CMSG_HDR + 4 * MAX_FDS bytes
            // and `fds.len() <= MAX_FDS`.
            unsafe {
                std::ptr::write_unaligned(base.cast::<ffi::cmsghdr>(), hdr);
                for (i, f) in fds.iter().enumerate() {
                    std::ptr::write_unaligned(
                        base.add(CMSG_HDR + 4 * i).cast::<i32>(),
                        f.as_fd().as_raw_fd(),
                    );
                }
            }
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = cmsg_align(CMSG_HDR + 4 * fds.len());
        }
        // SAFETY: as in `recv`; the kernel only reads the buffers.
        let r = unsafe { ffi::sendmsg(s.as_raw_fd(), &msg, MSG_NOSIGNAL) };
        if r < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        sent += r as usize;
        first = false;
    }
    Ok(())
}

/// Memory to share, without a file system: it is gone with the last one who
/// has it.
pub fn memory(len: u64) -> io::Result<File> {
    const MFD_CLOEXEC: u32 = 1;
    unsafe extern "C" {
        fn memfd_create(name: *const std::ffi::c_char, flags: u32) -> i32;
    }
    // SAFETY: a name that ends with NUL; the result is a new descriptor of
    // our own or an error.
    let file = unsafe {
        let fd = memfd_create(c"catostv".as_ptr(), MFD_CLOEXEC);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        File::from_raw_fd(fd)
    };
    file.set_len(len)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::{Read, Write};

    #[test]
    fn send_and_receive_without_fds() {
        let (a, b) = UnixStream::pair().unwrap();
        send(&a, b"hello", &[] as &[OwnedFd]).unwrap();
        let mut buf = [0u8; 16];
        let (n, fds) = recv(&b, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"hello");
        assert!(fds.is_empty());
        drop(a);
        let (n, fds) = recv(&b, &mut buf).unwrap();
        assert_eq!((n, fds.len()), (0, 0));
    }

    #[test]
    fn what_arrives_can_be_used_and_closes_itself() {
        let (a, b) = UnixStream::pair().unwrap();
        let (mut end, other) = UnixStream::pair().unwrap();
        let second = File::open("/dev/null").unwrap();
        send(&a, b"two", &[OwnedFd::from(other), OwnedFd::from(second)]).unwrap();
        let mut buf = [0u8; 16];
        let (n, mut fds) = recv(&b, &mut buf).unwrap();
        assert_eq!((&buf[..n], fds.len()), (&b"two"[..], 2));
        let mut got = UnixStream::from(fds.remove(0));
        got.write_all(b"ok").unwrap();
        drop((got, fds));
        // Nobody holds the other end any more: this ends.
        let mut all = Vec::new();
        end.read_to_end(&mut all).unwrap();
        assert_eq!(all, b"ok");
    }

    #[test]
    fn cmsg_sizes() {
        assert_eq!(CMSG_HDR, 16);
        assert_eq!(cmsg_align(16 + 4), 24);
        assert_eq!(cmsg_align(16 + 8), 24);
        assert_eq!(std::mem::size_of::<ffi::msghdr>(), 56);
        assert_eq!(std::mem::size_of::<ffi::iovec>(), 16);
    }
}
