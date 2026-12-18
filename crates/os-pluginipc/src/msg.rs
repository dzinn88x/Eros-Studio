// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Lemon Studio: https://github.com/ItsAlphaNeon/Lemon-Studio

//! Control messages between the DAW and a helper: parameters, MIDI, state. Length-prefixed bytes over a socket pair.
//! Fixed little-endian layouts, no pointers; a helper's bytes are never trusted (bad input gives [`Gone::Garbled`]).

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use crate::Gone;

/// Largest message accepted (a plugin's saved state can be large).
pub const MAX: usize = 64 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// DAW → helper: load the plugin at this path (`class` picks one inside a file; empty = the first).
    Load { path: String, class: String, rate: u32 },
    /// Helper → DAW: the plugin is loaded; the shape it wants.
    Loaded { inputs: u32, outputs: u32, latency: u32 },
    /// Helper → DAW: loading failed.
    Failed(String),
    SetParam { id: u32, value: f64 },
    /// DAW → helper: a MIDI event (up to three bytes) at a frame offset in the next block.
    Midi { frame: u32, data: [u8; 3] },
    GetState,
    State(Vec<u8>),
    SetState(Vec<u8>),
    /// DAW → helper: show or hide the editor; helper → DAW never.
    Editor { open: bool },
    /// DAW → helper: exit.
    Bye,
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::new();
        match self {
            Msg::Load { path, class, rate } => {
                b.push(1);
                put_str(&mut b, path);
                put_str(&mut b, class);
                b.extend_from_slice(&rate.to_le_bytes());
            }
            Msg::Loaded { inputs, outputs, latency } => {
                b.push(2);
                for v in [inputs, outputs, latency] {
                    b.extend_from_slice(&v.to_le_bytes());
                }
            }
            Msg::Failed(s) => {
                b.push(3);
                put_str(&mut b, s);
            }
            Msg::SetParam { id, value } => {
                b.push(4);
                b.extend_from_slice(&id.to_le_bytes());
                b.extend_from_slice(&value.to_le_bytes());
            }
            Msg::Midi { frame, data } => {
                b.push(5);
                b.extend_from_slice(&frame.to_le_bytes());
                b.extend_from_slice(data);
            }
            Msg::GetState => b.push(6),
            Msg::State(v) => {
                b.push(7);
                b.extend_from_slice(v);
            }
            Msg::SetState(v) => {
                b.push(8);
                b.extend_from_slice(v);
            }
            Msg::Editor { open } => {
                b.push(9);
                b.push(*open as u8);
            }
            Msg::Bye => b.push(10),
        }
        b
    }

    pub fn decode(b: &[u8]) -> Result<Msg, Gone> {
        let (&tag, r) = b.split_first().ok_or(Gone::Garbled)?;
        let u32_at = |o: usize| r.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap())).ok_or(Gone::Garbled);
        Ok(match tag {
            1 => {
                let (path, rest) = get_str(r)?;
                let (class, rest) = get_str(rest)?;
                let rate = u32::from_le_bytes(rest.get(..4).ok_or(Gone::Garbled)?.try_into().unwrap());
                Msg::Load { path, class, rate }
            }
            2 => Msg::Loaded { inputs: u32_at(0)?, outputs: u32_at(4)?, latency: u32_at(8)? },
            3 => Msg::Failed(get_str(r)?.0),
            4 => Msg::SetParam { id: u32_at(0)?, value: f64::from_le_bytes(r.get(4..12).ok_or(Gone::Garbled)?.try_into().unwrap()) },
            5 => Msg::Midi { frame: u32_at(0)?, data: r.get(4..7).ok_or(Gone::Garbled)?.try_into().unwrap() },
            6 => Msg::GetState,
            7 => Msg::State(r.to_vec()),
            8 => Msg::SetState(r.to_vec()),
            9 => Msg::Editor { open: *r.first().ok_or(Gone::Garbled)? != 0 },
            10 => Msg::Bye,
            _ => return Err(Gone::Garbled),
        })
    }
}

fn put_str(b: &mut Vec<u8>, s: &str) {
    b.extend_from_slice(&(s.len() as u32).to_le_bytes());
    b.extend_from_slice(s.as_bytes());
}

fn get_str(b: &[u8]) -> Result<(String, &[u8]), Gone> {
    let n = u32::from_le_bytes(b.get(..4).ok_or(Gone::Garbled)?.try_into().unwrap()) as usize;
    let s = b.get(4..4usize.checked_add(n).ok_or(Gone::Garbled)?).ok_or(Gone::Garbled)?;
    Ok((String::from_utf8(s.to_vec()).map_err(|_| Gone::Garbled)?, &b[4 + n..]))
}

/// One end of the control socket.
pub struct Wire {
    fd: OwnedFd,
}

impl Wire {
    pub fn pair() -> io::Result<(Wire, Wire)> {
        let mut fds = [0; 2];
        if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM | SOCK_CLOEXEC, 0, fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        for f in fds {
            unsafe { libc::fcntl(f, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        Ok(unsafe { (Wire { fd: OwnedFd::from_raw_fd(fds[0]) }, Wire { fd: OwnedFd::from_raw_fd(fds[1]) }) })
    }

    pub fn from_fd(fd: OwnedFd) -> Wire {
        Wire { fd }
    }

    pub fn raw_fd(&self) -> std::os::fd::RawFd {
        self.fd.as_raw_fd()
    }

    pub fn send(&self, m: &Msg) -> Result<(), Gone> {
        let body = m.encode();
        if body.len() > MAX {
            return Err(Gone::Garbled);
        }
        let mut all = (body.len() as u32).to_le_bytes().to_vec();
        all.extend_from_slice(&body);
        self.write_all(&all)
    }

    /// Waits up to `timeout` (`None`: for ever) for the next message.
    pub fn recv(&self, timeout: Option<Duration>) -> Result<Msg, Gone> {
        let end = timeout.map(|t| Instant::now() + t);
        let mut head = [0u8; 4];
        self.read_exact(&mut head, end)?;
        let n = u32::from_le_bytes(head) as usize;
        if n > MAX {
            return Err(Gone::Garbled);
        }
        let mut body = vec![0u8; n];
        self.read_exact(&mut body, end)?;
        Msg::decode(&body)
    }

    fn write_all(&self, mut b: &[u8]) -> Result<(), Gone> {
        while !b.is_empty() {
            let n = unsafe { libc::send(self.fd.as_raw_fd(), b.as_ptr().cast(), b.len(), NOSIGNAL) };
            if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if n <= 0 {
                return Err(Gone::Peer);
            }
            b = &b[n as usize..];
        }
        Ok(())
    }

    fn read_exact(&self, mut b: &mut [u8], end: Option<Instant>) -> Result<(), Gone> {
        while !b.is_empty() {
            let ms = match end {
                None => -1,
                Some(e) => e.saturating_duration_since(Instant::now()).as_millis().min(i32::MAX as u128) as i32,
            };
            let mut p = libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            let r = unsafe { libc::poll(&mut p, 1, ms) };
            if r < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if r < 0 {
                return Err(Gone::Peer);
            }
            if r == 0 {
                return Err(Gone::Timeout);
            }
            let n = unsafe { libc::recv(self.fd.as_raw_fd(), b.as_mut_ptr().cast(), b.len(), 0) };
            if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if n <= 0 {
                return Err(Gone::Peer);
            }
            b = &mut b[n as usize..];
        }
        Ok(())
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
const NOSIGNAL: libc::c_int = libc::MSG_NOSIGNAL;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const NOSIGNAL: libc::c_int = 0;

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
    fn every_message_survives_the_wire() {
        let (a, b) = Wire::pair().unwrap();
        let all = [
            Msg::Load { path: "/x/y.clap".into(), class: "".into(), rate: 48000 },
            Msg::Loaded { inputs: 2, outputs: 2, latency: 64 },
            Msg::Failed("nope".into()),
            Msg::SetParam { id: 7, value: 0.25 },
            Msg::Midi { frame: 9, data: [0x90, 60, 100] },
            Msg::GetState,
            Msg::State(vec![1, 2, 3]),
            Msg::SetState(vec![]),
            Msg::Editor { open: true },
            Msg::Bye,
        ];
        for m in &all {
            a.send(m).unwrap();
        }
        for m in &all {
            assert_eq!(&b.recv(Some(Duration::from_secs(1))).unwrap(), m);
        }
    }

    #[test]
    fn garbage_is_refused_not_trusted() {
        assert_eq!(Msg::decode(&[]), Err(Gone::Garbled));
        assert_eq!(Msg::decode(&[99]), Err(Gone::Garbled));
        assert_eq!(Msg::decode(&[1, 255, 255, 255, 255]), Err(Gone::Garbled), "a length past the end");
        assert_eq!(Msg::decode(&[4, 1, 0]), Err(Gone::Garbled), "truncated");
        let (a, b) = Wire::pair().unwrap();
        // A length over the cap.
        unsafe { libc::send(a.fd.as_raw_fd(), (u32::MAX).to_le_bytes().as_ptr().cast(), 4, 0) };
        assert_eq!(b.recv(Some(Duration::from_secs(1))), Err(Gone::Garbled));
    }

    #[test]
    fn a_silent_and_a_closed_peer_are_told_apart() {
        let (a, b) = Wire::pair().unwrap();
        assert_eq!(b.recv(Some(Duration::from_millis(20))), Err(Gone::Timeout));
        drop(a);
        assert_eq!(b.recv(Some(Duration::from_secs(1))), Err(Gone::Peer));
    }
}
