// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Plugin helper process transport (design: `docs/crash-guard-design.md`, option A).
//!
//! A third-party plugin runs in a helper process; if it crashes, only the helper dies and the DAW sees [`Gone`].
//! This crate is the wire between the two and knows nothing about plugin formats:
//! - [`shm::Shm`]: a block of shared memory that can be passed to the helper as a file descriptor;
//! - [`bell::Bell`]: a doorbell (a socket pair) that wakes the other side and reports its death;
//! - [`audio::Audio`]: one processing block through shared memory, one doorbell ring each way;
//! - [`msg`]: control messages (parameters, MIDI, state) as length-prefixed bytes over a socket.
//!
//! Unix only for now (Linux first, macOS through the same calls); Windows keeps its own guard.

#[cfg(unix)]
pub mod audio;
#[cfg(unix)]
pub mod bell;
#[cfg(unix)]
pub mod msg;
#[cfg(unix)]
pub mod shm;

/// The other process is gone (it crashed, exited or closed its end) or did not answer in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    /// The other end closed: the process ended.
    Peer,
    /// No answer within the time given.
    Timeout,
    /// The other side sent bytes that are not a valid message (a broken or hostile helper).
    Garbled,
}
