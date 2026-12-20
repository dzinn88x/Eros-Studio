// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Control messages between the DAW and a helper: parameters, MIDI, state. Length-prefixed bytes over a socket pair.
//! Fixed little-endian layouts, no pointers; a helper's bytes are never trusted (bad input gives [`Gone::Garbled`]).

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use crate::Gone;

/// Largest message accepted (a plugin's saved state can be large).
pub const MAX: usize = 64 << 20;

/// One parameter of the plugin, as the helper describes it (the host's `ParamInfo` without the dependency).
#[derive(Clone, Debug, PartialEq)]
pub struct WireParam {
    pub id: u32,
    pub name: String,
    pub unit: String,
    pub group: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub steps: u32,
    /// Bit 0 automatable, 1 read only, 2 hidden, 3 bypass, 4 enumerated.
    pub flags: u8,
}

/// A parameter change the plugin made by itself (its editor): a gesture's start, a value, a gesture's end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParamChange {
    Begin(u32),
    Value(u32, f64),
    End(u32),
}

/// Most parameters one plugin may list (a hostile helper cannot make the DAW allocate without bound).
pub const MAX_PARAMS: usize = 100_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// DAW → helper: the parameter list.
    GetParams,
    Params(Vec<WireParam>),
    /// DAW → helper: the current normalized value of each id; the answer has one per id, NaN for an unknown id.
    GetValues(Vec<u32>),
    Values(Vec<f64>),
    /// DAW → helper: open the plugin's editor inside the host window `parent` (an X11 window id: the id means the same
    /// in both processes, so the plugin builds its window as a child of the DAW's).
    OpenEditor { parent: u64, scale: f32 },
    EditorOpened(Result<(u32, u32), String>),
    /// DAW → helper, once per UI tick: the current value of each of `ids`, what the plugin changed by itself since the
    /// last poll, and the editor's size.
    Poll(Vec<u32>),
    Polled { values: Vec<f64>, events: Vec<ParamChange>, size: Option<(u32, u32)> },
    /// DAW → helper: the plugin's text for a value of a parameter; the answer is empty when it has none.
    GetText { id: u32, value: f64 },
    Text(Option<String>),
    /// DAW → helper: load the plugin at this path (`class` picks one inside a file; empty = the first).
    Load { path: String, class: String, rate: u32 },
    /// Helper → DAW: the plugin is loaded; the shape it wants.
    Loaded { inputs: u32, outputs: u32, latency: u32, editor: bool, caps: u32 },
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
    /// DAW → helper: start the plugin (activate it at the rate of `Load`) and begin serving audio blocks. A plugin
    /// takes its state before it is activated, so a `SetState` comes first. The helper answers with `Loaded` again
    /// (latency and capabilities are known only now), or `Failed`.
    Activate,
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
            Msg::Loaded { inputs, outputs, latency, editor, caps } => {
                b.push(2);
                for v in [inputs, outputs, latency] {
                    b.extend_from_slice(&v.to_le_bytes());
                }
                b.push(*editor as u8);
                b.extend_from_slice(&caps.to_le_bytes());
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
            Msg::GetParams => b.push(11),
            Msg::Activate => b.push(21),
            Msg::Params(v) => {
                b.push(12);
                b.extend_from_slice(&(v.len() as u32).to_le_bytes());
                for p in v {
                    b.extend_from_slice(&p.id.to_le_bytes());
                    put_str(&mut b, &p.name);
                    put_str(&mut b, &p.unit);
                    put_str(&mut b, &p.group);
                    for f in [p.min, p.max, p.default] {
                        b.extend_from_slice(&f.to_le_bytes());
                    }
                    b.extend_from_slice(&p.steps.to_le_bytes());
                    b.push(p.flags);
                }
            }
            Msg::GetValues(ids) => {
                b.push(13);
                for i in ids {
                    b.extend_from_slice(&i.to_le_bytes());
                }
            }
            Msg::Values(vs) => {
                b.push(14);
                for v in vs {
                    b.extend_from_slice(&v.to_le_bytes());
                }
            }
            Msg::GetText { id, value } => {
                b.push(15);
                b.extend_from_slice(&id.to_le_bytes());
                b.extend_from_slice(&value.to_le_bytes());
            }
            Msg::OpenEditor { parent, scale } => {
                b.push(17);
                b.extend_from_slice(&parent.to_le_bytes());
                b.extend_from_slice(&scale.to_le_bytes());
            }
            Msg::EditorOpened(r) => {
                b.push(18);
                match r {
                    Ok((w, h)) => {
                        b.push(0);
                        b.extend_from_slice(&w.to_le_bytes());
                        b.extend_from_slice(&h.to_le_bytes());
                    }
                    Err(e) => {
                        b.push(1);
                        put_str(&mut b, e);
                    }
                }
            }
            Msg::Poll(ids) => {
                b.push(19);
                for i in ids {
                    b.extend_from_slice(&i.to_le_bytes());
                }
            }
            Msg::Polled { values, events, size } => {
                b.push(20);
                b.extend_from_slice(&(values.len() as u32).to_le_bytes());
                for v in values {
                    b.extend_from_slice(&v.to_le_bytes());
                }
                b.extend_from_slice(&(events.len() as u32).to_le_bytes());
                for e in events {
                    let (k, id, v) = match *e {
                        ParamChange::Begin(i) => (0u8, i, 0.0),
                        ParamChange::Value(i, v) => (1, i, v),
                        ParamChange::End(i) => (2, i, 0.0),
                    };
                    b.push(k);
                    b.extend_from_slice(&id.to_le_bytes());
                    b.extend_from_slice(&v.to_le_bytes());
                }
                match size {
                    Some((w, h)) => {
                        b.push(1);
                        b.extend_from_slice(&w.to_le_bytes());
                        b.extend_from_slice(&h.to_le_bytes());
                    }
                    None => b.push(0),
                }
            }
            Msg::Text(t) => {
                b.push(16);
                match t {
                    Some(t) => {
                        b.push(1);
                        put_str(&mut b, t);
                    }
                    None => b.push(0),
                }
            }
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
            2 => Msg::Loaded { inputs: u32_at(0)?, outputs: u32_at(4)?, latency: u32_at(8)?, editor: *r.get(12).ok_or(Gone::Garbled)? != 0, caps: r.get(13..17).map(|x| u32::from_le_bytes(x.try_into().unwrap())).ok_or(Gone::Garbled)? },
            3 => Msg::Failed(get_str(r)?.0),
            4 => Msg::SetParam { id: u32_at(0)?, value: f64::from_le_bytes(r.get(4..12).ok_or(Gone::Garbled)?.try_into().unwrap()) },
            5 => Msg::Midi { frame: u32_at(0)?, data: r.get(4..7).ok_or(Gone::Garbled)?.try_into().unwrap() },
            6 => Msg::GetState,
            7 => Msg::State(r.to_vec()),
            8 => Msg::SetState(r.to_vec()),
            9 => Msg::Editor { open: *r.first().ok_or(Gone::Garbled)? != 0 },
            10 => Msg::Bye,
            11 => Msg::GetParams,
            21 => Msg::Activate,
            12 => {
                let mut c = Cursor(r);
                let n = c.u32()? as usize;
                if n > MAX_PARAMS {
                    return Err(Gone::Garbled);
                }
                let mut v = Vec::with_capacity(n.min(1024));
                for _ in 0..n {
                    v.push(WireParam {
                        id: c.u32()?,
                        name: c.str()?,
                        unit: c.str()?,
                        group: c.str()?,
                        min: c.f64()?,
                        max: c.f64()?,
                        default: c.f64()?,
                        steps: c.u32()?,
                        flags: c.u8()?,
                    });
                }
                Msg::Params(v)
            }
            13 => {
                if r.len() % 4 != 0 || r.len() / 4 > MAX_PARAMS {
                    return Err(Gone::Garbled);
                }
                Msg::GetValues(r.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
            }
            14 => {
                if r.len() % 8 != 0 || r.len() / 8 > MAX_PARAMS {
                    return Err(Gone::Garbled);
                }
                Msg::Values(r.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect())
            }
            15 => {
                let mut c = Cursor(r);
                Msg::GetText { id: c.u32()?, value: c.f64()? }
            }
            17 => {
                let mut c = Cursor(r);
                Msg::OpenEditor { parent: c.u64()?, scale: c.f32()? }
            }
            18 => {
                let mut c = Cursor(r);
                Msg::EditorOpened(if c.u8()? == 0 { Ok((c.u32()?, c.u32()?)) } else { Err(c.str()?) })
            }
            19 => {
                if r.len() % 4 != 0 || r.len() / 4 > MAX_PARAMS {
                    return Err(Gone::Garbled);
                }
                Msg::Poll(r.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
            }
            20 => {
                let mut c = Cursor(r);
                let n = c.u32()? as usize;
                if n > MAX_PARAMS {
                    return Err(Gone::Garbled);
                }
                let mut values = Vec::with_capacity(n.min(1024));
                for _ in 0..n {
                    values.push(c.f64()?);
                }
                let n = c.u32()? as usize;
                if n > MAX_PARAMS {
                    return Err(Gone::Garbled);
                }
                let mut events = Vec::with_capacity(n.min(1024));
                for _ in 0..n {
                    let (k, id, v) = (c.u8()?, c.u32()?, c.f64()?);
                    events.push(match k {
                        0 => ParamChange::Begin(id),
                        1 => ParamChange::Value(id, v),
                        2 => ParamChange::End(id),
                        _ => return Err(Gone::Garbled),
                    });
                }
                let size = if c.u8()? != 0 { Some((c.u32()?, c.u32()?)) } else { None };
                Msg::Polled { values, events, size }
            }
            16 => {
                let mut c = Cursor(r);
                Msg::Text(if c.u8()? != 0 { Some(c.str()?) } else { None })
            }
            _ => return Err(Gone::Garbled),
        })
    }
}

/// Reads fields off the front of a message; every read is bounds-checked.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Gone> {
        let (a, b) = self.0.split_at_checked(n).ok_or(Gone::Garbled)?;
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, Gone> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, Gone> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, Gone> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, Gone> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64, Gone> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn str(&mut self) -> Result<String, Gone> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| Gone::Garbled)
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
            Msg::Loaded { inputs: 2, outputs: 2, latency: 64, editor: true, caps: 5 },
            Msg::Failed("nope".into()),
            Msg::SetParam { id: 7, value: 0.25 },
            Msg::Midi { frame: 9, data: [0x90, 60, 100] },
            Msg::GetState,
            Msg::State(vec![1, 2, 3]),
            Msg::SetState(vec![]),
            Msg::Editor { open: true },
            Msg::Bye,
            Msg::GetParams,
            Msg::Activate,
            Msg::Params(vec![
                WireParam { id: 3, name: "Cutoff".into(), unit: "Hz".into(), group: "Filter".into(), min: 20.0, max: 20000.0, default: 0.5, steps: 0, flags: 1 },
                WireParam { id: 4, name: "Mode".into(), unit: "".into(), group: "".into(), min: 0.0, max: 3.0, default: 0.0, steps: 3, flags: 17 },
            ]),
            Msg::Params(vec![]),
            Msg::GetValues(vec![3, 4, 9]),
            Msg::Values(vec![0.25, f64::MAX]),
            Msg::GetText { id: 3, value: 0.75 },
            Msg::Text(Some("440 Hz".into())),
            Msg::Text(None),
            Msg::OpenEditor { parent: 0x4200007, scale: 1.5 },
            Msg::EditorOpened(Ok((640, 480))),
            Msg::EditorOpened(Err("no".into())),
            Msg::Poll(vec![1, 2]),
            Msg::Polled { values: vec![0.5, f64::NAN.max(0.0)], events: vec![ParamChange::Begin(1), ParamChange::Value(1, 0.3), ParamChange::End(1)], size: Some((10, 20)) },
            Msg::Polled { values: vec![], events: vec![], size: None },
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
        assert_eq!(Msg::decode(&[12, 255, 255, 255, 255]), Err(Gone::Garbled), "a parameter count far past the cap");
        assert_eq!(Msg::decode(&[12, 2, 0, 0, 0, 1, 0, 0, 0]), Err(Gone::Garbled), "parameters promised, none sent");
        assert_eq!(Msg::decode(&[13, 1, 2, 3]), Err(Gone::Garbled), "a partial id");
        assert_eq!(Msg::decode(&[20, 255, 255, 255, 255]), Err(Gone::Garbled), "a value count far past the cap");
        assert_eq!(Msg::decode(&[20, 0, 0, 0, 0, 1, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), Err(Gone::Garbled), "an unknown event kind");
        assert_eq!(Msg::decode(&[14, 1, 2, 3]), Err(Gone::Garbled), "a partial value");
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
