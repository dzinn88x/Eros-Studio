// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Plugins in a helper process (design: `docs/crash-guard-design.md`, option A). This crate has the DAW's side
//! ([`Remote`]) and the helper's program (`eros-plugin-host`, `src/bin`). Unix only; the helper loads CLAP plugins
//! for now.

pub mod events;
#[cfg(unix)]
mod remote;
#[cfg(unix)]
pub use remote::{Remote, Spawn};
#[cfg(unix)]
pub mod plugin;
