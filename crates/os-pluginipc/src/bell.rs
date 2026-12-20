// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! A doorbell: ring it to wake the other process, wait on it to be woken. Built on a socket pair, so a process that
//! ends (for any reason, a crash included) closes its end and the waiter learns of it at once.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::time::Duration;

use crate::Gone;

pub struct Bell {
    fd: OwnedFd,
}

impl Bell {
    /// Two connected ends, one for each process.
    pub fn pair() -> io::Result<(Bell, Bell)> {
        let mut fds = [0; 2];
        if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM | SOCK_CLOEXEC, 0, fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        for f in fds {
            unsafe { libc::fcntl(f, libc::F_SETFD, libc::FD_CLOEXEC) };
            set_nosigpipe(f);
        }
        Ok(unsafe { (Bell { fd: OwnedFd::from_raw_fd(fds[0]) }, Bell { fd: OwnedFd::from_raw_fd(fds[1]) }) })
    }

    /// Adopts an inherited descriptor.
    pub fn from_fd(fd: OwnedFd) -> Bell {
        Bell { fd }
    }

    pub fn raw_fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// Wakes the other side. `Gone::Peer` when it has ended.
    pub fn ring(&self) -> Result<(), Gone> {
        loop {
            let n = unsafe { libc::send(self.fd.as_raw_fd(), [1u8].as_ptr().cast(), 1, SEND_FLAGS) };
            if n == 1 {
                return Ok(());
            }
            match io::Error::last_os_error().kind() {
                io::ErrorKind::Interrupted => continue,
                // A full socket means the other side already has rings pending: it will wake.
                io::ErrorKind::WouldBlock => return Ok(()),
                _ => return Err(Gone::Peer),
            }
        }
    }

    /// Waits for one ring (`None`: for ever).
    pub fn wait(&self, timeout: Option<Duration>) -> Result<(), Gone> {
        let ms = timeout.map_or(-1, |t| t.as_millis().min(i32::MAX as u128) as i32);
        let mut p = libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        loop {
            let r = unsafe { libc::poll(&mut p, 1, ms) };
            if r < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(Gone::Peer);
            }
            if r == 0 {
                return Err(Gone::Timeout);
            }
            let mut b = [0u8; 1];
            let n = unsafe { libc::recv(self.fd.as_raw_fd(), b.as_mut_ptr().cast(), 1, 0) };
            return match n {
                1 => Ok(()),
                // Closed (0) or failed: the other process is gone.
                _ => Err(Gone::Peer),
            };
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
const SEND_FLAGS: libc::c_int = libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const SEND_FLAGS: libc::c_int = libc::MSG_DONTWAIT;

#[cfg(any(target_os = "linux", target_os = "android"))]
fn set_nosigpipe(_: RawFd) {}
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn set_nosigpipe(fd: RawFd) {
    let one: libc::c_int = 1;
    unsafe { libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_NOSIGPIPE, (&one as *const libc::c_int).cast(), 4) };
}

/// Close-on-exec from the start: a descriptor made first and marked later can leak into a process another thread forks
/// in between. (macOS has no such flag for sockets; the helper is started from one thread there, see `Remote::spawn`.)
#[cfg(any(target_os = "linux", target_os = "android"))]
const SOCK_CLOEXEC: libc::c_int = libc::SOCK_CLOEXEC;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const SOCK_CLOEXEC: libc::c_int = 0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_wakes_the_other_side_and_a_dropped_end_is_noticed() {
        let (a, b) = Bell::pair().unwrap();
        assert_eq!(b.wait(Some(Duration::from_millis(10))), Err(Gone::Timeout));
        a.ring().unwrap();
        assert_eq!(b.wait(Some(Duration::from_secs(1))), Ok(()));
        drop(a);
        assert_eq!(b.wait(Some(Duration::from_secs(1))), Err(Gone::Peer));
        assert_eq!(b.ring(), Err(Gone::Peer));
    }
}
