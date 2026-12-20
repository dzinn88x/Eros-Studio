// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! A plugin that runs in a helper process, as the host's own [`Plugin`]: the engine and the UI use it as they use any
//! other instance. When the helper ends (a crash, a hang) the instance is stopped: an instrument plays silence, an
//! effect passes the sound through, and [`Plugin::stopped`] says why, as for a contained crash in process.
//!
//! (On by default; `EROS_SANDBOX=0` turns it off.)
//!
//! What it does not carry yet (each answers "none" as a plugin without it would): its plugin menus, notes it puts
//! out, extra outputs, sidechain, transport.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Arc;

use os_engine::{HostedEffect, Instrument, NoteLevels, TransportInfo};
use os_host::guard::RUNTIME_ERROR;
use os_host::{Attention, Descriptor, Kind, ParamInfo, Plugin, SharedPlugin};
use os_pluginipc::Gone;
use os_pluginipc::msg::ParamChange;

use crate::events::{self, Ev, Timed};
use crate::{Remote, Spawn};

/// Frames per helper block; a longer call is split.
const MAX_FRAMES: u32 = 4096;
/// Calls kept for the next block (more are dropped: nothing is processing).
const MAX_QUEUED: usize = 8192;

const CAP_TUNES_BY_BEND: u32 = 1;
const CAP_TAKES_TUNING: u32 = 2;
const CAP_VOICE_GAINS: u32 = 4;
const CAP_VOICE_ENDS: u32 = 8;

/// The `eros-plugin-host` program: `EROS_PLUGIN_HOST`, else the one next to this program.
pub fn helper_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("EROS_PLUGIN_HOST") {
        return Some(PathBuf::from(p));
    }
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("eros-plugin-host");
    p.exists().then_some(p)
}

/// Whether third-party plugins run in helper processes: yes, unless `EROS_SANDBOX` is `0`, `off`, `false` or `no` (the
/// way back to loading them in the app, where a crash is contained only by the signal guard).
pub fn enabled() -> bool {
    !std::env::var("EROS_SANDBOX").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

/// Creates plugin `desc` (a CLAP or VST 3 plugin) in a helper process, at 48 kHz until [`Plugin::activate`] says otherwise.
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
        wire_events: Vec::new(),
        scratch: [Vec::new(), Vec::new()],
        params: Vec::new(),
        index_of: HashMap::new(),
        values: RefCell::new(Vec::new()),
        started_at: 0,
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
    /// The engine's calls since the last block.
    events: Vec<Timed>,
    /// One block's calls as bytes.
    wire_events: Vec<u8>,
    /// An effect's input, copied out of the buffers it overwrites.
    scratch: [Vec<f32>; 2],
    /// The parameters, listed once at start (they stay listed if the helper ends).
    params: Vec<ParamInfo>,
    index_of: HashMap<u32, usize>,
    /// Their values as last read (refreshed on every UI tick).
    values: RefCell<Vec<f64>>,
    /// The rate the helper was started for (0 rate: not activated yet).
    started_at: u32,
    has_editor: bool,
    editor_open: bool,
    editor_size: Option<(u32, u32)>,
    /// What the plugin changed by itself, for `take_param_events`.
    changes: Vec<os_host::ParamEvent>,
}

/// The bytes of the calls that belong to the block `start..end` of a call of `total` frames. A call for a moment goes
/// with the block its frame falls in (one past the end of the call, with the last); one for no moment (`Reset`,
/// `BendRange`) with the first; the transport with every block, moved along to the block's start.
fn block_events(events: &[Timed], start: usize, end: usize, total: usize, first: bool, rate: u32, out: &mut Vec<u8>) {
    out.clear();
    let last = end == total;
    for (off, ev) in events {
        let at = *off as usize;
        let (ev, off) = match ev {
            Ev::BendRange(_) | Ev::Reset if first => (ev.clone(), 0),
            Ev::BendRange(_) | Ev::Reset => continue,
            Ev::Transport(t) => (Ev::Transport(t.advanced(start as u64, rate)), 0),
            _ if (at >= start && at < end) || (last && at >= end) => (ev.clone(), (at - start).min(end - start - 1) as u32),
            _ => continue,
        };
        let before = out.len();
        events::encode(out, off, &ev);
        if out.len() > os_pluginipc::audio::EVENT_BYTES {
            // Whole events only: what does not fit is dropped.
            out.truncate(before);
        }
    }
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
    fn caps(&self) -> u32 {
        self.remote.borrow().as_ref().map_or(0, |r| r.caps)
    }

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
        // Started, not activated: a plugin takes its state first (`activate`).
        self.rate = 0;
        self.started_at = rate;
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

    /// Queues an engine call for the next block (`offset` frames into it).
    fn push(&mut self, offset: u32, ev: Ev) {
        if self.stopped.is_none() && self.events.len() < MAX_QUEUED {
            self.events.push((offset, ev));
        }
    }

    /// Runs `left.len()` frames through the helper in blocks; `fx`: the sound in the buffers goes in. The calls queued
    /// since the last block go with the block their frame falls in (their offsets counting from this call's start).
    fn run(&mut self, rate: u32, left: &mut [f32], right: &mut [f32], fx: bool) {
        let total = left.len();
        if self.rate == 0 {
            // Not activated yet: the engine has not given it a rate. Silence for an instrument, the sound passes for an effect.
            self.events.clear();
            if !fx {
                left.fill(0.0);
                right.fill(0.0);
            }
            return;
        }
        let events = std::mem::take(&mut self.events);
        if total == 0 {
            // Nothing is processed: the calls wait for the next block.
            self.events = events;
            return;
        }
        let mut start = 0;
        let mut first = true;
        while start < total {
            if !self.alive() {
                if !fx {
                    left[start..].fill(0.0);
                    right[start..].fill(0.0);
                }
                return;
            }
            let end = (start + MAX_FRAMES as usize).min(total);
            block_events(&events, start, end, total, first, rate, &mut self.wire_events);
            first = false;
            let r = self.remote.get_mut().as_mut().unwrap();
            let (l, rt) = (&mut left[start..end], &mut right[start..end]);
            let result = if fx {
                self.scratch[0].clear();
                self.scratch[0].extend_from_slice(l);
                self.scratch[1].clear();
                self.scratch[1].extend_from_slice(rt);
                r.process(&[&self.scratch[0], &self.scratch[1]], &self.wire_events, &mut [l, rt])
            } else {
                r.process(&[], &self.wire_events, &mut [l, rt])
            };
            if result.is_err() && fx {
                // A failed block of an effect passes the sound through.
                l.copy_from_slice(&self.scratch[0]);
                rt.copy_from_slice(&self.scratch[1]);
            }
            if end == total {
                break;
            }
            start = end;
        }
    }
}

impl Instrument for RemotePlugin {
    fn note_on(&mut self, offset: u32, key: u8, velocity: f32) {
        self.push(offset, Ev::NoteOn { key, velocity });
    }

    fn note_off(&mut self, offset: u32, key: u8) {
        self.push(offset, Ev::NoteOff { key });
    }

    fn note_on_from(&mut self, offset: u32, key: u8, velocity: f32, start: f32) {
        self.push(offset, Ev::NoteOnFrom { key, velocity, start });
    }

    fn note_start(&mut self, offset: u32, key: u8, velocity: f32, start: f32, levels: NoteLevels) {
        self.push(offset, Ev::NoteStart { key, velocity, start, levels });
    }

    fn choke(&mut self, offset: u32, key: u8) {
        self.push(offset, Ev::Choke { key });
    }

    fn voice_start(&mut self, offset: u32, key: u8, velocity: f32, start: f32, end: f32, levels: NoteLevels, voice: u32) {
        self.push(offset, Ev::VoiceStart { key, velocity, start, end, levels, voice });
    }

    fn voice_gains(&self) -> bool {
        self.caps() & CAP_VOICE_GAINS != 0
    }

    fn voice_ends(&self) -> bool {
        self.caps() & CAP_VOICE_ENDS != 0
    }

    fn voice_gain(&mut self, offset: u32, voice: u32, gain: f32) {
        self.push(offset, Ev::VoiceGain { voice, gain });
    }

    fn voice_choke(&mut self, offset: u32, key: u8, voice: u32) {
        self.push(offset, Ev::VoiceChoke { key, voice });
    }

    fn tune(&mut self, offset: u32, key: u8, semitones: f32) {
        self.push(offset, Ev::Tune { key, semitones });
    }

    fn set_bend_range(&mut self, semitones: u32) {
        self.push(0, Ev::BendRange(semitones));
    }

    fn takes_tuning(&self) -> bool {
        self.caps() & CAP_TAKES_TUNING != 0
    }

    fn tunes_by_bend(&self) -> bool {
        self.caps() & CAP_TUNES_BY_BEND != 0
    }

    fn param(&mut self, offset: u32, index: u32, value: f64) {
        self.push(offset, Ev::Param { index, value });
    }

    fn param_range(&self, index: usize) -> Option<(f64, f64)> {
        self.params.get(index).map(|p| (p.min, p.max))
    }

    fn midi(&mut self, offset: u32, bytes: [u8; 3]) {
        self.push(offset, Ev::Midi(bytes));
    }

    fn transport(&mut self, info: &TransportInfo) {
        // Only the latest transport of a call counts.
        self.events.retain(|(_, e)| !matches!(e, Ev::Transport(_)));
        self.push(0, Ev::Transport(*info));
    }

    fn active(&self) -> bool {
        self.stopped.is_none() && self.remote.borrow().as_ref().is_some_and(|r| r.reply[0] != 0)
    }

    fn voices(&self) -> usize {
        self.remote.borrow().as_ref().map_or(0, |r| r.reply[1] as usize)
    }

    fn process(&mut self, rate: u32, left: &mut [f32], right: &mut [f32]) {
        self.run(rate, left, right, false);
    }

    fn reset(&mut self) {
        self.events.clear();
        self.push(0, Ev::Reset);
    }
}

impl HostedEffect for RemotePlugin {
    fn process_fx(&mut self, rate: u32, left: &mut [f32], right: &mut [f32]) {
        self.run(rate, left, right, true);
    }

    fn param_range_fx(&self, index: usize) -> Option<(f64, f64)> {
        self.params.get(index).map(|p| (p.min, p.max))
    }

    fn reset_fx(&mut self) {
        self.events.clear();
        self.push(0, Ev::Reset);
    }

    fn param_fx(&mut self, offset: u32, index: u32, value: f64) {
        self.push(offset, Ev::Param { index, value });
    }

    fn transport_fx(&mut self, info: &TransportInfo) {
        self.events.retain(|(_, e)| !matches!(e, Ev::Transport(_)));
        self.push(0, Ev::Transport(*info));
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
        if self.rate == rate && self.remote.borrow().is_some() {
            return true;
        }
        // The helper waits, not activated, for the state the host gives before this (`load_state`). At another rate than
        // it was started for, or after it was activated, a new one starts with the state the plugin has now.
        let restart = self.rate != 0 || self.started_at != rate || self.remote.borrow().is_none();
        let state = if restart { self.save_state() } else { None };
        let result = if restart { self.start(rate) } else { Ok(()) }.and_then(|()| match self.remote.get_mut().as_mut() {
            Some(r) => r.activate(state.as_deref()),
            None => Err("not running".into()),
        });
        match result {
            Ok(()) => {
                self.rate = rate;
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
    matches!(d.format, os_host::Format::Clap | os_host::Format::Vst3) && matches!(d.kind, Kind::Instrument | Kind::Effect)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offsets(bytes: &[u8]) -> Vec<(u32, Ev)> {
        events::decode(bytes)
    }

    #[test]
    fn a_long_call_is_split_and_every_call_lands_in_its_block_at_its_frame() {
        let evs: Vec<Timed> = vec![
            (0, Ev::Reset),
            (0, Ev::BendRange(2)),
            (5, Ev::NoteOn { key: 60, velocity: 1.0 }),
            (4096, Ev::NoteOff { key: 60 }),
            (5000, Ev::Param { index: 1, value: 0.5 }),
            (9000, Ev::Midi([0xE0, 0, 64])),
        ];
        let mut b = Vec::new();
        // 9000 frames, blocks 0..4096, 4096..8192, 8192..9000.
        block_events(&evs, 0, 4096, 9000, true, 48_000, &mut b);
        assert_eq!(offsets(&b), vec![(0, Ev::Reset), (0, Ev::BendRange(2)), (5, Ev::NoteOn { key: 60, velocity: 1.0 })]);
        block_events(&evs, 4096, 8192, 9000, false, 48_000, &mut b);
        assert_eq!(offsets(&b), vec![(0, Ev::NoteOff { key: 60 }), (904, Ev::Param { index: 1, value: 0.5 })]);
        block_events(&evs, 8192, 9000, 9000, false, 48_000, &mut b);
        // The one at frame 9000 is past the end of the call: it goes with the last block, at its last frame.
        assert_eq!(offsets(&b), vec![(807, Ev::Midi([0xE0, 0, 64]))]);
    }

    #[test]
    fn the_transport_goes_with_every_block_moved_to_its_start() {
        let t = TransportInfo { playing: true, tempo: 120.0, frame: 0, beats: 0.0, bar_start: 0.0, bar: 0, numerator: 4, denominator: 4, looping: None };
        let evs: Vec<Timed> = vec![(0, Ev::Transport(t))];
        let mut b = Vec::new();
        block_events(&evs, 0, 4096, 8192, true, 48_000, &mut b);
        assert_eq!(offsets(&b), vec![(0, Ev::Transport(t))]);
        block_events(&evs, 4096, 8192, 8192, false, 48_000, &mut b);
        match &offsets(&b)[0].1 {
            Ev::Transport(m) => {
                assert_eq!(m.frame, 4096);
                assert!((m.beats - 4096.0 / 24_000.0).abs() < 1e-9, "{}", m.beats);
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn calls_that_do_not_fit_the_block_are_dropped_whole() {
        let evs: Vec<Timed> = (0..20_000u32).map(|i| (i % 100, Ev::NoteOn { key: 60, velocity: 1.0 })).collect();
        let mut b = Vec::new();
        block_events(&evs, 0, 4096, 4096, true, 48_000, &mut b);
        assert!(b.len() <= os_pluginipc::audio::EVENT_BYTES);
        let n = offsets(&b).len();
        assert_eq!(n * 10, b.len(), "only whole events (10 bytes each)");
        assert!(n > 6000 && n < 20_000);
    }
}

#[cfg(test)]
mod env_tests {
    use super::*;

    /// Reads the variable of this process: set it for the length of one test only (tests here do not share it).
    #[test]
    fn on_unless_switched_off() {
        // SAFETY: nothing else in this test binary reads or writes the environment while this runs.
        unsafe {
            std::env::remove_var("EROS_SANDBOX");
            assert!(enabled());
            for off in ["0", "off", "FALSE", " no "] {
                std::env::set_var("EROS_SANDBOX", off);
                assert!(!enabled(), "{off}");
            }
            for on in ["1", "on", "", "yes"] {
                std::env::set_var("EROS_SANDBOX", on);
                assert!(enabled(), "{on}");
            }
            std::env::remove_var("EROS_SANDBOX");
        }
    }
}
