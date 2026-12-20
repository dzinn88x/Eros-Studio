// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Shared memory: a file descriptor for a block of bytes that both processes map.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

/// A mapped block of shared memory. Sending its [`Shm::fd`] to the other process (by inheritance or over a socket) and
/// calling [`Shm::map`] there gives the same bytes.
pub struct Shm {
    fd: OwnedFd,
    ptr: *mut u8,
    len: usize,
}

// The block is plain bytes shared between processes; users synchronise access with a doorbell.
unsafe impl Send for Shm {}
unsafe impl Sync for Shm {}

impl Shm {
    /// Creates a zeroed block of `len` bytes.
    pub fn create(len: usize) -> io::Result<Shm> {
        let fd = new_fd()?;
        if unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Shm::map(fd, len)
    }

    /// Maps the block behind `fd` (from the other process's [`Shm::create`]).
    pub fn map(fd: OwnedFd, len: usize) -> io::Result<Shm> {
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0) };
        if p == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Shm { fd, ptr: p.cast(), len })
    }

    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    /// A second descriptor for the same block, to hand to another process.
    pub fn duplicate_fd(&self) -> io::Result<OwnedFd> {
        let d = unsafe { libc::fcntl(self.fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
        if d < 0 { Err(io::Error::last_os_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(d) }) }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn as_ptr(&self) -> *mut u8 {
        self.ptr
    }
}

impl Drop for Shm {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.ptr.cast(), self.len) };
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn new_fd() -> io::Result<OwnedFd> {
    let fd = unsafe { libc::memfd_create(c"eros-plugin".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(fd) }) }
}

/// Elsewhere (macOS): a named object that is unlinked at once, so only the descriptor keeps it.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn new_fd() -> io::Result<OwnedFd> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let name = std::ffi::CString::new(format!("/eros-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))).unwrap();
    let fd = unsafe { libc::shm_open(name.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_EXCL, 0o600) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    unsafe { libc::shm_unlink(name.as_ptr()) };
    unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_mappings_of_one_block_see_the_same_bytes() {
        let a = Shm::create(4096).unwrap();
        let b = Shm::map(a.duplicate_fd().unwrap(), 4096).unwrap();
        unsafe { a.as_ptr().write(42) };
        assert_eq!(unsafe { b.as_ptr().read() }, 42);
        assert_eq!(unsafe { b.as_ptr().add(4095).read() }, 0, "zeroed");
    }
}
