// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Lemon Studio: https://github.com/ItsAlphaNeon/Lemon-Studio

//! A plugin that runs in a helper process, as the host's own [`Plugin`]: the engine and the UI use it as they use any
//! other instance. When the helper ends (a crash, a hang) the instance is stopped: an instrument plays silence, an
//! effect passes the sound through, and [`Plugin::stopped`] says why, as for a contained crash in process.
//!
//! What it does not carry yet (each answers "none" as a plugin without it would): its plugin menus, notes it puts
//! out, extra outputs, sidechain, transport.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Arc;

use os_engine::{HostedEffect, Instrument};
use os_host::guard::RUNTIME_ERROR;
use os_host::{Attention, Descriptor, Kind, ParamInfo, Plugin, SharedPlugin};
use os_pluginipc::Gone;
use os_pluginipc::msg::ParamChange;

use crate::{Remote, Spawn};

/// Frames per helper block; a longer call is split.
const MAX_FRAMES: u32 = 4096;

/// The `eros-plugin-host` program: `EROS_PLUGIN_HOST`, else the one next to this program.
pub fn helper_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("EROS_PLUGIN_HOST") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("eros-plugin-host");
    p.exists().then_some(p)
}

/// Whether third-party plugins run in helper processes: `EROS_SANDBOX=1` (opt in while the editor is not carried over).
pub fn enabled() -> bool {
    std::env::var_os("EROS_SANDBOX").is_some_and(|v| v != "0" && !v.is_empty())
}

/// Creates plugin `desc` (a CLAP plugin) in a helper process, at 48 kHz until [`Plugin::activate`] says otherwise.
/// `Err`: the helper could not start or the plugin did not load (what the plugin said, or that its helper ended).
pub fn create(desc: Descriptor, helper: PathBuf) -> Result<SharedPlugin, String> {
    let mut p = RemotePlugin {
        desc,
        helper,
        remote: RefCell::new(None),
        rate: 0,
        state: RefCell::new(None),
        stopped: None,
        attention: Arc::new(Attention::default()),
        events: Vec::new(),
        scratch: [Vec::new(), Vec::new()],
        params: Vec::new(),
        index_of: HashMap::new(),
        values: RefCell::new(Vec::new()),
        has_editor: false,
        editor_open: false,
        editor_size: None,
        changes: Vec::new(),
    };
    p.start(48_000)?;
    Ok(Arc::new(std::sync::Mutex::new(p)))
}

pub struct RemotePlugin {
    desc: Descriptor,
    helper: PathBuf,
    /// In a `RefCell` because saving the state (`&self`) talks to the helper. The instance is only used under its lock.
    remote: RefCell<Option<Remote>>,
    rate: u32,
    /// The state last saved or loaded: what a stopped instance saves, and what a restarted one gets.
    state: RefCell<Option<Vec<u8>>>,
    stopped: Option<u32>,
    attention: Arc<Attention>,
    /// MIDI for the call in progress (offset in frames from its start).
    events: Vec<(u32, [u8; 3])>,
    /// An effect's input, copied out of the buffers it overwrites.
    scratch: [Vec<f32>; 2],
    /// The parameters, listed once at start (they stay listed if the helper ends).
    params: Vec<ParamInfo>,
    index_of: HashMap<u32, usize>,
    /// Their values as last read (refreshed on every UI tick).
    values: RefCell<Vec<f64>>,
    has_editor: bool,
    editor_open: bool,
    editor_size: Option<(u32, u32)>,
    /// What the plugin changed by itself, for `take_param_events`.
    changes: Vec<os_host::ParamEvent>,
}

fn param_info(p: &os_pluginipc::msg::WireParam) -> ParamInfo {
    ParamInfo {
        id: p.id,
        name: p.name.clone(),
        unit: p.unit.clone(),
        group: p.group.clone(),
        min: p.min,
        max: p.max,
        default: p.default,
        steps: p.steps,
        automatable: p.flags & 1 != 0,
        read_only: p.flags & 2 != 0,
        hidden: p.flags & 4 != 0,
        bypass: p.flags & 8 != 0,
        enumerated: p.flags & 16 != 0,
    }
}

fn code_of(why: Gone, signal: Option<i32>) -> u32 {
    match (why, signal) {
        (_, Some(libc::SIGSEGV | libc::SIGBUS)) => 0xC000_0005,
        (_, Some(libc::SIGILL)) => 0xC000_001D,
        (_, Some(libc::SIGFPE)) => 0xC000_0090,
        _ => RUNTIME_ERROR,
    }
}

impl RemotePlugin {
    /// Starts the helper at `rate` and reads the parameter list the first time.
    fn start(&mut self, rate: u32) -> Result<(), String> {
        *self.remote.get_mut() = None;
        let spawn = Spawn { helper: &self.helper, path: &self.desc.path, id: &self.desc.id, rate, max_frames: MAX_FRAMES };
        let mut r = Remote::spawn(spawn)?;
        if self.params.is_empty() {
            let list = r.params().map_err(|g| format!("the plugin helper ended while listing parameters ({g:?})"))?;
            self.params = list.iter().map(param_info).collect();
            self.index_of = self.params.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
        }
        let ids: Vec<u32> = self.params.iter().map(|p| p.id).collect();
        *self.values.get_mut() = r.values(&ids).unwrap_or_else(|_| vec![f64::NAN; ids.len()]);
        self.has_editor = r.editor;
        // An editor open at a restart is gone with the old helper.
        self.editor_open = false;
        self.editor_size = None;
        *self.remote.get_mut() = Some(r);
        self.rate = rate;
        Ok(())
    }

    /// Notes the helper's end, once: the instance is stopped from now on.
    fn check(&mut self) {
        if self.stopped.is_some() {
            return;
        }
        let mut remote = self.remote.borrow_mut();
        let Some(r) = remote.as_mut() else { return };
        if let Some(why) = r.gone() {
            let sig = r.crash_signal();
            drop(remote);
            self.stopped = Some(code_of(why, sig));
            self.attention.raise();
        }
    }

    fn alive(&mut self) -> bool {
        self.check();
        self.stopped.is_none() && self.remote.borrow().is_some()
    }

    /// Runs `left.len()` frames through the helper in blocks; `fx`: the sound in the buffers goes in.
    fn run(&mut self, left: &mut [f32], right: &mut [f32], fx: bool) {
        let total = left.len();
        let mut start = 0;
        while start < total {
            if !self.alive() {
                if !fx {
                    left[start..].fill(0.0);
                    right[start..].fill(0.0);
                }
                return;
            }
            let end = (start + MAX_FRAMES as usize).min(total);
            let last = end == total;
            let r = self.remote.get_mut().as_mut().unwrap();
            for &(off, d) in &self.events {
                let off = off as usize;
                if (off >= start && off < end) || (last && off >= end) {
                    r.midi(off.saturating_sub(start).min(end - start - 1) as u32, d);
                }
            }
            let (l, rt) = (&mut left[start..end], &mut right[start..end]);
            let result = if fx {
                self.scratch[0].clear();
                self.scratch[0].extend_from_slice(l);
                self.scratch[1].clear();
                self.scratch[1].extend_from_slice(rt);
                r.process(&[&self.scratch[0], &self.scratch[1]], &mut [l, rt])
            } else {
                r.process(&[], &mut [l, rt])
            };
            if result.is_err() && fx {
                // A failed block of an effect passes the sound through.
                l.copy_from_slice(&self.scratch[0]);
                rt.copy_from_slice(&self.scratch[1]);
            }
            start = end;
        }
        self.events.clear();
    }
}

impl Instrument for RemotePlugin {
    fn note_on(&mut self, offset: u32, key: u8, velocity: f32) {
        let v = (velocity.clamp(0.0, 1.0) * 127.0).round().max(1.0) as u8;
        self.events.push((offset, [0x90, key & 0x7F, v]));
    }

    fn note_off(&mut self, offset: u32, key: u8) {
        self.events.push((offset, [0x80, key & 0x7F, 0]));
    }

    fn process(&mut self, _rate: u32, left: &mut [f32], right: &mut [f32]) {
        self.run(left, right, false);
    }

    fn reset(&mut self) {
        // All notes off on every channel the helper understands (controller 123).
        self.events.push((0, [0xB0, 123, 0]));
    }
}

impl HostedEffect for RemotePlugin {
    fn reset_fx(&mut self) {
        self.events.push((0, [0xB0, 123, 0]));
    }

    fn process_fx(&mut self, _rate: u32, left: &mut [f32], right: &mut [f32]) {
        self.run(left, right, true);
    }
}

impl Plugin for RemotePlugin {
    fn desc(&self) -> &Descriptor {
        &self.desc
    }

    fn activate(&mut self, rate: u32) -> bool {
        if self.stopped.is_some() {
            return false;
        }
        if self.remote.borrow().is_some() && self.rate == rate {
            return true;
        }
        // A new rate: start again with the state the plugin had.
        let state = self.save_state();
        match self.start(rate) {
            Ok(()) => {
                if let Some(s) = state {
                    self.load_state(&s);
                }
                true
            }
            Err(why) => {
                eprintln!("{}: {why}", self.desc.name);
                self.stopped = Some(RUNTIME_ERROR);
                self.attention.raise();
                false
            }
        }
    }

    fn idle(&mut self) {
        self.check();
        if self.stopped.is_some() || self.params.is_empty() {
            return;
        }
        let ids: Vec<u32> = self.params.iter().map(|p| p.id).collect();
        if let Some(r) = self.remote.get_mut().as_mut()
            && let Ok((values, events, size)) = r.poll(&ids)
        {
            *self.values.get_mut() = values;
            self.editor_size = size;
            for e in events {
                let e = match e {
                    ParamChange::Begin(i) => os_host::ParamEvent::Begin(i),
                    ParamChange::Value(i, v) => os_host::ParamEvent::Value(i, v),
                    ParamChange::End(i) => os_host::ParamEvent::End(i),
                };
                self.changes.push(e);
            }
        }
    }

    fn take_param_events(&mut self) -> Vec<os_host::ParamEvent> {
        std::mem::take(&mut self.changes)
    }

    fn param_count(&self) -> usize {
        self.params.len()
    }

    fn param_info(&self, index: usize) -> Option<ParamInfo> {
        self.params.get(index).cloned()
    }

    fn param_value(&self, id: u32) -> Option<f64> {
        let v = *self.values.borrow().get(*self.index_of.get(&id)?)?;
        (!v.is_nan()).then_some(v)
    }

    fn param_text(&self, id: u32, value: f64) -> Option<String> {
        if self.stopped.is_some() || !self.index_of.contains_key(&id) {
            return None;
        }
        self.remote.borrow_mut().as_mut()?.text(id, value.clamp(0.0, 1.0)).ok().flatten()
    }

    fn set_param(&mut self, id: u32, value: f64) -> bool {
        let Some(&i) = self.index_of.get(&id) else { return false };
        let value = value.clamp(0.0, 1.0);
        if let Some(v) = self.values.get_mut().get_mut(i) {
            *v = value;
        }
        if self.stopped.is_none()
            && let Some(r) = self.remote.get_mut().as_mut()
        {
            let _ = r.set_param(id, value);
        }
        true
    }

    fn has_editor(&self) -> bool {
        self.has_editor
    }
    fn editor_open(&self) -> bool {
        self.editor_open
    }
    /// `parent` is an X11 window id (what the host's plugin window gives): the plugin builds its window in the helper
    /// as that window's child.
    fn open_editor(&mut self, parent: *mut c_void, scale: f32) -> Result<(u32, u32), String> {
        if !self.alive() {
            return Err(format!("{} stopped", self.desc.name));
        }
        if !self.has_editor {
            return Err(format!("{} has no editor", self.desc.name));
        }
        let size = self.remote.get_mut().as_mut().ok_or("not running")?.open_editor(parent as usize as u64, scale)?;
        self.editor_open = true;
        self.editor_size = Some(size);
        Ok(size)
    }
    fn editor_size(&self) -> Option<(u32, u32)> {
        if self.editor_open { self.editor_size } else { None }
    }
    fn close_editor(&mut self) {
        if self.editor_open {
            self.editor_open = false;
            self.editor_size = None;
            if self.stopped.is_none()
                && let Some(r) = self.remote.get_mut().as_mut()
            {
                r.close_editor();
            }
        }
    }

    fn save_state(&self) -> Option<Vec<u8>> {
        if self.stopped.is_none()
            && let Some(r) = self.remote.borrow_mut().as_mut()
            && let Ok(s) = r.save_state()
        {
            *self.state.borrow_mut() = Some(s);
        }
        self.state.borrow().clone()
    }

    fn load_state(&mut self, data: &[u8]) -> bool {
        *self.state.get_mut() = Some(data.to_vec());
        match self.remote.get_mut().as_mut() {
            Some(r) => r.load_state(data).is_ok(),
            None => true,
        }
    }

    fn latency(&self) -> u32 {
        self.remote.borrow().as_ref().map_or(0, |r| r.latency)
    }

    fn stopped(&self) -> Option<u32> {
        self.stopped
    }

    fn attention(&self) -> Option<Arc<Attention>> {
        Some(self.attention.clone())
    }
}

/// True for the plugin kinds the helper can run.
pub fn runs_here(d: &Descriptor) -> bool {
    d.format == os_host::Format::Clap && matches!(d.kind, Kind::Instrument | Kind::Effect)
}
