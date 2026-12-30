// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros Chopper engine: one sample played in one of three ways. Classic plays it up and down the keyboard (loop
//! forward or ping-pong with a crossfade, ADSR, a state-variable filter, glide, mono or poly); One-Shot plays the
//! whole sound from any key; Slice cuts the sound at its transients, on a tempo grid or in equal parts and puts each
//! slice on a key from [`BASE_NOTE`]. Nothing is allocated, locked or freed while it plays: a [`Chop`] is handed over
//! whole through [`Chopper::swap`] and the old one is left for the caller to drop on another thread. Re-timing a sound
//! (stretch without pitch change, pitch without length change) is done by [`retimed`] on the editor's thread, never
//! while playing. Written for Eros Studio.

use std::sync::Arc;

use crate::drumpad::{Clip, FilterKind};
use crate::synth::{Adsr, Env, Stage, Svf};

pub const VOICES: usize = 24;
/// The key of slice 1.
pub const BASE_NOTE: u8 = 36;
/// Most slices (keys `BASE_NOTE`..`BASE_NOTE + 64`).
pub const MAX_SLICES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Classic,
    OneShot,
    Slice,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Classic, Mode::OneShot, Mode::Slice];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Classic => "Classic",
            Mode::OneShot => "One-Shot",
            Mode::Slice => "Slice",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Mode::Classic => "classic",
            Mode::OneShot => "oneshot",
            Mode::Slice => "slice",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loop {
    Off,
    Forward,
    PingPong,
}

impl Loop {
    pub const ALL: [Loop; 3] = [Loop::Off, Loop::Forward, Loop::PingPong];

    pub fn name(self) -> &'static str {
        match self {
            Loop::Off => "Off",
            Loop::Forward => "Forward",
            Loop::PingPong => "Ping-pong",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Loop::Off => "off",
            Loop::Forward => "forward",
            Loop::PingPong => "pingpong",
        }
    }
}

/// Everything a sample's playing is set by.
#[derive(Debug, Clone, PartialEq)]
pub struct Chop {
    pub name: String,
    /// Where the sound came from (the engine does not read it; the file keeps it).
    pub path: String,
    pub clip: Option<Arc<Clip>>,
    pub mode: Mode,
    pub volume: f32,
    /// -1 (left) to 1 (right).
    pub pan: f32,
    /// -24 to 24 semitones.
    pub pitch: f32,
    /// The key the sound is at its own pitch on (Classic).
    pub root: u8,
    /// The part played, 0..1 of the sound's length.
    pub start: f32,
    pub end: f32,
    /// Seconds.
    pub fade_in: f32,
    pub fade_out: f32,
    pub loop_mode: Loop,
    /// The loop's points, 0..1 of the sound's length.
    pub loop_start: f32,
    pub loop_end: f32,
    /// Seconds of crossfade at a forward loop's seam.
    pub xfade: f32,
    pub adsr: Adsr,
    pub filter: FilterKind,
    pub cutoff: f32,
    pub reso: f32,
    pub reverse: bool,
    /// Seconds a note takes to glide to the next one's pitch.
    pub glide: f32,
    /// Classic: one voice, notes glide into each other.
    pub mono: bool,
    /// One-Shot and Slice: a note-off ends the sound (else it plays to its end).
    pub gate: bool,
    /// Slice: a new slice cuts the ones still playing.
    pub choke: bool,
    /// Slice: play at the project's tempo (the speed follows it; the pitch follows the speed).
    pub sync: bool,
    /// The sound's own tempo (0: unknown).
    pub src_bpm: f32,
    /// Where the slices start, in frames of the sound (the first is 0).
    pub slices: Vec<usize>,
}

impl Default for Chop {
    fn default() -> Chop {
        Chop {
            name: String::new(),
            path: String::new(),
            clip: None,
            mode: Mode::Slice,
            volume: 0.8,
            pan: 0.0,
            pitch: 0.0,
            root: 60,
            start: 0.0,
            end: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            loop_mode: Loop::Off,
            loop_start: 0.0,
            loop_end: 1.0,
            xfade: 0.01,
            adsr: Adsr { attack: 0.0, decay: 0.2, sustain: 1.0, release: 0.05 },
            filter: FilterKind::Off,
            cutoff: 8000.0,
            reso: 0.2,
            reverse: false,
            glide: 0.0,
            mono: false,
            gate: false,
            choke: true,
            sync: false,
            src_bpm: 0.0,
            slices: Vec::new(),
        }
    }
}

/// A loop shorter than this (in frames) is not a loop.
const MIN_LOOP: f64 = 16.0;

impl Chop {
    /// Puts every setting in its range.
    pub fn clamp(&mut self) {
        let c = |v: f32, a: f32, b: f32| if v.is_finite() { v.clamp(a, b) } else { a };
        self.volume = c(self.volume, 0.0, 1.5);
        self.pan = c(self.pan, -1.0, 1.0);
        self.pitch = c(self.pitch, -24.0, 24.0);
        self.root = self.root.min(127);
        self.start = c(self.start, 0.0, 1.0);
        self.end = c(self.end, 0.0, 1.0).max(self.start);
        self.fade_in = c(self.fade_in, 0.0, 10.0);
        self.fade_out = c(self.fade_out, 0.0, 10.0);
        self.loop_start = c(self.loop_start, self.start, self.end);
        self.loop_end = c(self.loop_end, self.loop_start, self.end);
        self.xfade = c(self.xfade, 0.0, 2.0);
        self.cutoff = c(self.cutoff, 20.0, 20000.0);
        self.reso = c(self.reso, 0.0, 1.0);
        self.glide = c(self.glide, 0.0, 5.0);
        self.src_bpm = if self.src_bpm.is_finite() && self.src_bpm >= 0.0 { self.src_bpm.min(999.0) } else { 0.0 };
        let a = &mut self.adsr;
        a.attack = c(a.attack, 0.0, 10.0);
        a.decay = c(a.decay, 0.0, 10.0);
        a.sustain = c(a.sustain, 0.0, 1.0);
        a.release = c(a.release, 0.0, 10.0);
        let frames = self.clip.as_ref().map_or(usize::MAX, |c| c.frames());
        self.slices.sort_unstable();
        self.slices.dedup();
        self.slices.retain(|s| *s < frames);
        self.slices.truncate(MAX_SLICES);
    }

    /// The frames `slice` covers (its start to the next slice's, the last one to the end of the part played).
    pub fn slice_range(&self, slice: usize) -> Option<(usize, usize)> {
        let n = self.clip.as_ref()?.frames();
        let a = *self.slices.get(slice)?;
        let z = self.slices.get(slice + 1).copied().unwrap_or_else(|| (f64::from(self.end) * n as f64) as usize).min(n);
        (z > a + 1).then_some((a, z))
    }

    /// The slice a frame of the sound is in.
    pub fn slice_at(&self, frame: usize) -> Option<usize> {
        let i = self.slices.partition_point(|s| *s <= frame);
        (i > 0).then(|| i - 1)
    }

    /// Slices at the sound's transients (`rise_db`: how sudden a rise is a hit, about 6) and moves each cut to a
    /// sign change. Returns how many slices there are.
    pub fn slice_by_transients(&mut self, rise_db: f32) -> usize {
        let Some(c) = self.clip.clone() else { return 0 };
        let mut s = crate::transients::detect(&c.left, &c.right, c.rate, rise_db);
        crate::transients::zero_cross(&mut s, &c.left, &c.right, c.rate);
        self.slices = s;
        self.clamp();
        self.slices.len()
    }

    /// Slices on a grid of `beats` (1 = quarter notes, 0.5 = eighths, 0.25 = sixteenths) at `bpm`, the tempo the sound
    /// is in (also kept as its own tempo).
    pub fn slice_by_grid(&mut self, beats: f64, bpm: f32) -> usize {
        let Some(c) = self.clip.clone() else { return 0 };
        if bpm <= 0.0 || beats <= 0.0 {
            return 0;
        }
        let step = beats * 60.0 / f64::from(bpm) * f64::from(c.rate);
        let n = c.frames() as f64;
        let mut s = Vec::new();
        let mut at = f64::from(self.start) * n;
        while at < f64::from(self.end) * n - 1.0 && s.len() < MAX_SLICES {
            s.push(at.round() as usize);
            at += step;
        }
        self.slices = s;
        self.src_bpm = bpm;
        self.clamp();
        self.slices.len()
    }

    /// `parts` slices of the same length.
    pub fn slice_evenly(&mut self, parts: usize) -> usize {
        let Some(c) = self.clip.clone() else { return 0 };
        let parts = parts.clamp(1, MAX_SLICES);
        let n = c.frames() as f64;
        let (a, z) = (f64::from(self.start) * n, f64::from(self.end) * n);
        self.slices = (0..parts).map(|i| (a + (z - a) * i as f64 / parts as f64).round() as usize).collect();
        self.clamp();
        self.slices.len()
    }

    /// The slices as notes of a pattern, one after the other the way the sound goes: (start beat, beats, key). Their
    /// lengths are those of the slices at the sound's own tempo (`bpm` when it has none).
    pub fn sequence(&self, bpm: f32) -> Vec<(f64, f64, u8)> {
        let Some(c) = self.clip.as_ref() else { return Vec::new() };
        let bpm = f64::from(if self.src_bpm > 0.0 { self.src_bpm } else { bpm }.max(1.0));
        let mut beat = 0.0;
        let mut out = Vec::new();
        for i in 0..self.slices.len() {
            if let Some((a, z)) = self.slice_range(i) {
                let beats = (z - a) as f64 / f64::from(c.rate) * bpm / 60.0;
                out.push((beat, beats, BASE_NOTE + i as u8));
                beat += beats;
            }
        }
        out
    }

    /// The setting as `.echop` text (the sound is named by its path, not stored).
    pub fn to_text(&self) -> String {
        let d = Chop::default();
        let mut t = String::from("# Eros Chopper (.echop)\nformat = 1\n");
        let mut line = |k: &str, v: String| t += &format!("{k} = {v}\n");
        if !self.name.is_empty() {
            line("name", self.name.clone());
        }
        if !self.path.is_empty() {
            line("sample", self.path.clone());
        }
        line("mode", self.mode.key().into());
        macro_rules! num {
            ($f:ident, $k:expr) => {
                if self.$f != d.$f {
                    line($k, self.$f.to_string());
                }
            };
        }
        num!(volume, "volume");
        num!(pan, "pan");
        num!(pitch, "pitch");
        num!(root, "root");
        num!(start, "start");
        num!(end, "end");
        num!(fade_in, "fade_in");
        num!(fade_out, "fade_out");
        num!(loop_start, "loop_start");
        num!(loop_end, "loop_end");
        num!(xfade, "xfade");
        num!(cutoff, "cutoff");
        num!(reso, "reso");
        num!(glide, "glide");
        num!(src_bpm, "src_bpm");
        if self.loop_mode != d.loop_mode {
            line("loop", self.loop_mode.key().into());
        }
        if self.adsr != d.adsr {
            line("adsr", format!("{} {} {} {}", self.adsr.attack, self.adsr.decay, self.adsr.sustain, self.adsr.release));
        }
        if self.filter != d.filter {
            line("filter", ["off", "lp", "hp", "bp"][self.filter as usize].into());
        }
        for (name, v, dv) in [("reverse", self.reverse, d.reverse), ("mono", self.mono, d.mono), ("gate", self.gate, d.gate), ("choke", self.choke, d.choke), ("sync", self.sync, d.sync)] {
            if v != dv {
                line(name, v.to_string());
            }
        }
        if !self.slices.is_empty() {
            line("slices", self.slices.iter().map(usize::to_string).collect::<Vec<_>>().join(" "));
        }
        t
    }

    /// Reads `.echop` text (the sound is not loaded: `path` names it). The number of lines it could not read goes with it.
    pub fn from_text(text: &str) -> (Chop, usize) {
        let mut c = Chop::default();
        let mut skipped = 0;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Some((k, v)) = line.split_once('=') else {
                skipped += 1;
                continue;
            };
            skipped += usize::from(!c.set(k.trim(), v.trim()));
        }
        c.clamp();
        (c, skipped)
    }

    fn set(&mut self, key: &str, v: &str) -> bool {
        let f = |s: &str| s.parse::<f32>().ok();
        let b = |s: &str| s.parse::<bool>().ok();
        macro_rules! put {
            ($field:expr, $val:expr) => {
                match $val {
                    Some(x) => {
                        $field = x;
                        true
                    }
                    None => false,
                }
            };
        }
        match key {
            "format" => true,
            "name" => {
                self.name = v.into();
                true
            }
            "sample" => {
                self.path = v.into();
                true
            }
            "mode" => put!(self.mode, Mode::ALL.into_iter().find(|m| m.key() == v)),
            "loop" => put!(self.loop_mode, Loop::ALL.into_iter().find(|m| m.key() == v)),
            "filter" => put!(self.filter, [FilterKind::Off, FilterKind::Lp, FilterKind::Hp, FilterKind::Bp].into_iter().zip(["off", "lp", "hp", "bp"]).find(|(_, n)| *n == v).map(|(k, _)| k)),
            "volume" => put!(self.volume, f(v)),
            "pan" => put!(self.pan, f(v)),
            "pitch" => put!(self.pitch, f(v)),
            "root" => put!(self.root, v.parse::<u8>().ok()),
            "start" => put!(self.start, f(v)),
            "end" => put!(self.end, f(v)),
            "fade_in" => put!(self.fade_in, f(v)),
            "fade_out" => put!(self.fade_out, f(v)),
            "loop_start" => put!(self.loop_start, f(v)),
            "loop_end" => put!(self.loop_end, f(v)),
            "xfade" => put!(self.xfade, f(v)),
            "cutoff" => put!(self.cutoff, f(v)),
            "reso" => put!(self.reso, f(v)),
            "glide" => put!(self.glide, f(v)),
            "src_bpm" => put!(self.src_bpm, f(v)),
            "reverse" => put!(self.reverse, b(v)),
            "mono" => put!(self.mono, b(v)),
            "gate" => put!(self.gate, b(v)),
            "choke" => put!(self.choke, b(v)),
            "sync" => put!(self.sync, b(v)),
            "adsr" => {
                let n: Vec<f32> = v.split_whitespace().filter_map(f).collect();
                put!(self.adsr, (n.len() == 4).then(|| Adsr { attack: n[0], decay: n[1], sustain: n[2], release: n[3] }))
            }
            "slices" => {
                let n: Vec<usize> = v.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                let ok = n.len() == v.split_whitespace().count();
                if ok {
                    self.slices = n;
                }
                ok
            }
            _ => false,
        }
    }
}

/// The sound stretched to `ratio` times its length (2 doubles it) and shifted by `semitones`, each independent of the
/// other (formants kept where they are with `formants`). Slow: for the editor's thread.
pub fn retimed(clip: &Clip, ratio: f64, semitones: f64, formants: bool) -> Clip {
    let frames = ((clip.frames() as f64 * ratio.clamp(0.1, 10.0)).round() as usize).max(2);
    let (left, right) = crate::stretch::whole_formant(&clip.left, &clip.right, clip.rate, frames, 2f64.powf(semitones / 12.0), formants.then_some(1.0));
    Clip { rate: clip.rate, left, right }
}

impl Chop {
    /// Takes `new` (the result of [`retimed`], `ratio` times as long) as the sound; slices follow its length and the
    /// sound's own tempo drops as it gets longer.
    pub fn use_retimed(&mut self, new: Clip, ratio: f64) {
        for s in &mut self.slices {
            *s = (*s as f64 * ratio).round() as usize;
        }
        if self.src_bpm > 0.0 {
            self.src_bpm = (f64::from(self.src_bpm) / ratio) as f32;
        }
        self.clip = Some(Arc::new(new));
        self.clamp();
    }
}

#[derive(Clone, Copy)]
struct Voice {
    on: bool,
    key: u8,
    vel: f32,
    pos: f64,
    /// +1 forward, -1 backward.
    dir: f64,
    /// The pitch now and where it glides to, in semitones from the sound's own.
    semi: f32,
    target: f32,
    /// The frames the voice plays.
    a: f64,
    z: f64,
    env: Env,
    held: bool,
    age: u64,
    killing: bool,
    kill: f32,
    slice: i16,
    fil: [Svf; 2],
}

const IDLE: Voice = Voice { on: false, key: 0, vel: 0.0, pos: 0.0, dir: 1.0, semi: 0.0, target: 0.0, a: 0.0, z: 0.0, env: Env::OFF, held: false, age: 0, killing: false, kill: 1.0, slice: -1, fil: [Svf { s1: 0.0, s2: 0.0 }; 2] };

/// Four-point cubic through `y0..y3` at `t` (0..1 between `y1` and `y2`).
fn hermite(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let c1 = 0.5 * (y2 - y0);
    let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    ((c3 * t + c2) * t + c1) * t + y1
}

fn read(x: &[f32], pos: f64) -> f32 {
    let last = x.len() as isize - 1;
    let ip = pos.floor();
    let t = (pos - ip) as f32;
    let at = |k: isize| x[(ip as isize + k).clamp(0, last) as usize];
    hermite(at(-1), at(0), at(1), at(2), t)
}

pub struct Chopper {
    rate: f32,
    bpm: f32,
    pub gain: f32,
    chop: Box<Chop>,
    voices: [Voice; VOICES],
    /// Keys held (bit n: key n), for the mono voice to go back to.
    down: u128,
    /// The pitch the last note had, for a glide to start from.
    last_semi: f32,
    clock: u64,
}

impl Chopper {
    pub fn new(rate: f32) -> Chopper {
        Chopper { rate, bpm: 120.0, gain: 0.8, chop: Box::default(), voices: [IDLE; VOICES], down: 0, last_semi: 0.0, clock: 0 }
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.max(8000.0);
    }

    /// The project's tempo (a synced Slice follows it).
    pub fn set_tempo(&mut self, bpm: f32) {
        if bpm.is_finite() && bpm > 1.0 {
            self.bpm = bpm;
        }
    }

    pub fn chop(&self) -> &Chop {
        &self.chop
    }

    /// The settings the audio thread may change each block without a swap (volume, pan, pitch from the host).
    pub fn chop_mut(&mut self) -> &mut Chop {
        &mut self.chop
    }

    /// Takes `other` and leaves the old one in its place for the caller to drop later (on another thread).
    pub fn swap(&mut self, other: &mut Box<Chop>) {
        std::mem::swap(&mut self.chop, other);
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.on).count()
    }

    /// How many voices play slice `slice`.
    pub fn playing(&self, slice: usize) -> usize {
        self.voices.iter().filter(|v| v.on && usize::from(v.slice.max(0) as u16) == slice && v.slice >= 0).count()
    }

    /// Where each voice is in the sound, 0..1 (-1: not playing).
    pub fn cursors(&self) -> [f32; VOICES] {
        let n = self.chop.clip.as_ref().map_or(1, |c| c.frames().max(1)) as f64;
        std::array::from_fn(|i| if self.voices[i].on { (self.voices[i].pos / n).clamp(0.0, 1.0) as f32 } else { -1.0 })
    }

    pub fn all_off(&mut self) {
        self.voices = [IDLE; VOICES];
        self.down = 0;
    }

    pub fn note_on(&mut self, key: u8, vel: f32) {
        let key = key.min(127);
        self.down |= 1u128 << key;
        let c = &*self.chop;
        let Some(clip) = c.clip.as_ref().filter(|c| c.frames() > 1) else { return };
        let n = clip.frames() as f64;
        let (semi, a, z, slice) = match c.mode {
            Mode::Classic => (f32::from(key) - f32::from(c.root), f64::from(c.start) * n, f64::from(c.end) * n, -1),
            Mode::OneShot => (0.0, f64::from(c.start) * n, f64::from(c.end) * n, -1),
            Mode::Slice => {
                if key < BASE_NOTE {
                    return;
                }
                let i = usize::from(key - BASE_NOTE);
                let Some((a, z)) = c.slice_range(i) else { return };
                (0.0, a as f64, z as f64, i as i16)
            }
        };
        if z - a < 2.0 {
            return;
        }
        let vel = vel.clamp(0.0, 1.0);
        // Mono: a note played over a held one glides to the new pitch on the same voice.
        if c.mode == Mode::Classic
            && c.mono
            && let Some(v) = self.voices.iter_mut().find(|v| v.on && v.held && !v.killing)
        {
            v.target = semi;
            v.key = key;
            v.vel = vel;
            if c.glide <= 0.0 {
                v.semi = semi;
            }
            if v.env.stage == Stage::Release {
                v.env.stage = Stage::Attack;
            }
            return;
        }
        if c.mode == Mode::Slice && c.choke {
            for v in self.voices.iter_mut().filter(|v| v.on) {
                v.killing = true;
            }
        }
        let start_semi = if c.mode == Mode::Classic && c.glide > 0.0 { self.last_semi } else { semi };
        self.last_semi = semi;
        let reverse = c.reverse;
        self.clock += 1;
        let slot = self.voices.iter().position(|v| !v.on).unwrap_or_else(|| self.voices.iter().enumerate().min_by_key(|(_, v)| v.age).map_or(0, |(i, _)| i));
        self.voices[slot] = Voice {
            on: true,
            key,
            vel,
            pos: if reverse { z - 1.0 } else { a },
            dir: if reverse { -1.0 } else { 1.0 },
            semi: start_semi,
            target: semi,
            a,
            z,
            env: Env { stage: Stage::Attack, v: 0.0 },
            held: true,
            age: self.clock,
            killing: false,
            kill: 1.0,
            slice,
            fil: [Svf::default(); 2],
        };
    }

    pub fn note_off(&mut self, key: u8) {
        let key = key.min(127);
        self.down &= !(1u128 << key);
        let gate = self.chop.mode == Mode::Classic || self.chop.gate;
        if !gate {
            return;
        }
        let mono = self.chop.mode == Mode::Classic && self.chop.mono;
        // Mono: another key still down takes the voice back (the highest one).
        if mono && self.down != 0 {
            let back = 127 - self.down.leading_zeros() as u8;
            let semi = f32::from(back) - f32::from(self.chop.root);
            for v in self.voices.iter_mut().filter(|v| v.on && v.held && v.key == key) {
                v.target = semi;
                v.key = back;
                if self.chop.glide <= 0.0 {
                    v.semi = semi;
                }
            }
            return;
        }
        for v in self.voices.iter_mut().filter(|v| v.on && v.key == key && v.held) {
            v.held = false;
            v.env.stage = Stage::Release;
        }
    }

    /// Adds `outs[0].len()` frames of stereo sound to `outs` (left, right).
    pub fn render(&mut self, outs: &mut [&mut [f32]]) {
        if outs.len() < 2 {
            return;
        }
        let frames = outs[0].len().min(outs[1].len());
        let rate = self.rate;
        let c = &*self.chop;
        let Some(clip) = c.clip.as_ref() else { return };
        if clip.frames() < 2 {
            return;
        }
        let crate_rate = f64::from(clip.rate);
        let nfr = clip.frames() as f64;
        let kill_fall = (-6.9 / (0.005 * rate)).exp();
        let (pl, pr) = {
            let t = (c.pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
            (t.cos(), t.sin())
        };
        let gain = c.volume * self.gain * std::f32::consts::SQRT_2;
        let (g, k) = ((std::f32::consts::PI * (c.cutoff / rate).min(0.49)).tan(), 2.0 - 1.96 * c.reso);
        let glide_k = if c.glide > 0.0 { 1.0 - (-1.0 / (c.glide * rate)).exp() } else { 1.0 };
        let gate = c.mode == Mode::Classic || c.gate;
        let sync = if c.mode == Mode::Slice && c.sync && c.src_bpm > 0.0 { f64::from(self.bpm / c.src_bpm) } else { 1.0 };
        let (la, lz) = (f64::from(c.loop_start) * nfr, f64::from(c.loop_end) * nfr);
        let looping = c.mode == Mode::Classic && c.loop_mode != Loop::Off && !c.reverse && lz - la >= MIN_LOOP;
        let xf = (f64::from(c.xfade) * crate_rate).min((lz - la) * 0.5).max(0.0);
        let fade_in = f64::from(c.fade_in * rate);
        let fade_out = f64::from(c.fade_out * rate);
        for v in self.voices.iter_mut().filter(|v| v.on) {
            for i in 0..frames {
                let inside = if looping { true } else if v.dir > 0.0 { v.pos < v.z - 1.0 } else { v.pos > v.a };
                if !inside {
                    v.on = false;
                    break;
                }
                v.semi += (v.target - v.semi) * glide_k;
                let step = 2f64.powf(f64::from(v.semi + c.pitch) / 12.0) * crate_rate / f64::from(rate) * sync;
                let (mut sl, mut sr) = (read(&clip.left, v.pos), read(&clip.right, v.pos));
                if looping && c.loop_mode == Loop::Forward && xf > 1.0 && v.pos > lz - xf {
                    // Equal-power crossfade into the same sound one loop earlier (it lines up at the seam).
                    let w = ((v.pos - (lz - xf)) / xf).clamp(0.0, 1.0) as f32;
                    let (wa, wb) = ((w * std::f32::consts::FRAC_PI_2).cos(), (w * std::f32::consts::FRAC_PI_2).sin());
                    let back = v.pos - (lz - la);
                    sl = sl * wa + read(&clip.left, back) * wb;
                    sr = sr * wa + read(&clip.right, back) * wb;
                }
                if c.filter != FilterKind::Off {
                    let pick = |o: crate::synth::Outs| match c.filter {
                        FilterKind::Lp => o.lp,
                        FilterKind::Hp => o.hp,
                        _ => o.bp,
                    };
                    sl = pick(v.fil[0].run(sl, g, k));
                    sr = pick(v.fil[1].run(sr, g, k));
                }
                let mut e = v.env.step(&c.adsr, rate);
                if !gate && v.env.stage == Stage::Sustain {
                    e = c.adsr.sustain;
                }
                let played = if v.dir > 0.0 { v.pos - v.a } else { v.z - v.pos };
                let left = if v.dir > 0.0 { v.z - v.pos } else { v.pos - v.a };
                let mut f = 1.0f32;
                if fade_in > 0.0 {
                    f *= ((played / (fade_in * step)) as f32).min(1.0);
                }
                if fade_out > 0.0 && !looping {
                    f *= ((left / (fade_out * step)) as f32).min(1.0);
                }
                if v.killing {
                    v.kill *= kill_fall;
                    if v.kill < 1.0e-3 {
                        v.on = false;
                        break;
                    }
                }
                let s = gain * v.vel * e * f * v.kill;
                outs[0][i] += sl * s * pl;
                outs[1][i] += sr * s * pr;
                v.pos += v.dir * step;
                if looping {
                    match c.loop_mode {
                        Loop::PingPong => {
                            if v.dir > 0.0 && v.pos >= lz {
                                v.pos = 2.0 * lz - v.pos;
                                v.dir = -1.0;
                            } else if v.dir < 0.0 && v.pos <= la {
                                v.pos = 2.0 * la - v.pos;
                                v.dir = 1.0;
                            }
                        }
                        _ => {
                            if v.pos >= lz {
                                v.pos -= lz - la;
                            }
                        }
                    }
                }
                if v.env.stage == Stage::Idle {
                    v.on = false;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;

    fn sine(hz: f32, secs: f32) -> Vec<f32> {
        (0..(RATE * secs) as usize).map(|i| (std::f32::consts::TAU * hz * i as f32 / RATE).sin() * 0.8).collect()
    }

    fn clip_of(x: Vec<f32>) -> Arc<Clip> {
        Arc::new(Clip { rate: RATE as u32, left: x.clone(), right: x })
    }

    fn chopper(chop: Chop) -> Chopper {
        let mut c = Chopper::new(RATE);
        c.swap(&mut Box::new(chop));
        c
    }

    fn run(c: &mut Chopper, frames: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
        c.render(&mut [&mut l, &mut r]);
        l
    }

    fn at_hz(x: &[f32], hz: f32) -> f32 {
        let (mut c, mut s) = (0.0f32, 0.0f32);
        for (i, v) in x.iter().enumerate() {
            let w = std::f32::consts::TAU * hz * i as f32 / RATE;
            c += v * w.cos();
            s += v * w.sin();
        }
        2.0 * (c * c + s * s).sqrt() / x.len() as f32
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// Four notes of 0.5 s each, a different pitch for each (a made-up break).
    fn four_hits() -> Arc<Clip> {
        let mut x = Vec::new();
        for hz in [200.0, 400.0, 800.0, 1600.0] {
            let n = (RATE * 0.5) as usize;
            x.extend((0..n).map(|i| (std::f32::consts::TAU * hz * i as f32 / RATE).sin() * 0.8 * (-(i as f32) / RATE * 6.0).exp().max(0.05)));
        }
        clip_of(x)
    }

    #[test]
    fn classic_plays_the_sound_at_its_pitch_on_the_root_and_an_octave_up_twelve_keys_higher() {
        let mut ch = Chop { mode: Mode::Classic, clip: Some(clip_of(sine(300.0, 1.0))), root: 60, ..Chop::default() };
        ch.clamp();
        let mut c = chopper(ch);
        c.note_on(60, 1.0);
        let x = run(&mut c, 9600);
        assert!(at_hz(&x, 300.0) > 0.4 && at_hz(&x, 600.0) < 0.05);
        c.all_off();
        c.note_on(72, 1.0);
        let x = run(&mut c, 9600);
        assert!(at_hz(&x, 600.0) > 0.4 && at_hz(&x, 300.0) < 0.05, "{} {}", at_hz(&x, 600.0), at_hz(&x, 300.0));
    }

    #[test]
    fn one_shot_plays_the_whole_sound_from_any_key_and_frees_the_voice() {
        let mut c = chopper(Chop { mode: Mode::OneShot, clip: Some(clip_of(sine(300.0, 0.25))), ..Chop::default() });
        c.note_on(20, 1.0);
        c.note_off(20);
        assert_eq!(c.active_voices(), 1);
        let x = run(&mut c, 9000);
        assert!(at_hz(&x, 300.0) > 0.4, "a note-off does not cut a one-shot");
        run(&mut c, 9000);
        assert_eq!(c.active_voices(), 0);
        // With the gate on a note-off ends it.
        c.chop_mut().gate = true;
        c.note_on(20, 1.0);
        c.note_off(20);
        let x = run(&mut c, 9000);
        assert!(rms(&x[6000..]) < 1e-3);
    }

    #[test]
    fn a_loop_keeps_a_held_note_going_past_the_sound_and_ping_pong_too() {
        for lp in [Loop::Forward, Loop::PingPong] {
            let mut ch = Chop { mode: Mode::Classic, loop_mode: lp, loop_start: 0.2, loop_end: 0.8, clip: Some(clip_of(sine(300.0, 0.5))), ..Chop::default() };
            ch.clamp();
            let mut c = chopper(ch);
            c.note_on(60, 1.0);
            run(&mut c, 48000);
            assert_eq!(c.active_voices(), 1, "{lp:?}");
            let x = run(&mut c, 4800);
            assert!(rms(&x) > 0.3, "{lp:?} still sounds after two seconds");
            c.note_off(60);
            run(&mut c, 48000);
            assert_eq!(c.active_voices(), 0, "{lp:?} released");
        }
    }

    #[test]
    fn the_crossfade_hides_the_seam_of_a_forward_loop() {
        // A sine of 300 Hz looped at points that do not match: the crossfade keeps the jump small.
        let seam = |xfade: f32| {
            let mut ch = Chop { mode: Mode::Classic, loop_mode: Loop::Forward, loop_start: 0.1, loop_end: 0.5137, xfade, clip: Some(clip_of(sine(300.0, 1.0))), ..Chop::default() };
            ch.clamp();
            let mut c = chopper(ch);
            c.note_on(60, 1.0);
            let x = run(&mut c, 48000);
            x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max)
        };
        assert!(seam(0.02) < seam(0.0) * 0.6, "{} {}", seam(0.02), seam(0.0));
    }

    #[test]
    fn slices_sit_on_the_keys_from_the_base_note() {
        let mut ch = Chop { mode: Mode::Slice, clip: Some(four_hits()), ..Chop::default() };
        assert_eq!(ch.slice_by_transients(6.0), 4);
        let mut c = chopper(ch);
        for (i, hz) in [200.0, 400.0, 800.0, 1600.0].into_iter().enumerate() {
            c.all_off();
            c.note_on(BASE_NOTE + i as u8, 1.0);
            let x = run(&mut c, 4800);
            assert!(at_hz(&x, hz) > 0.3, "slice {i} is the {hz} Hz hit ({})", at_hz(&x, hz));
        }
        c.all_off();
        c.note_on(BASE_NOTE + 9, 1.0);
        c.note_on(10, 1.0);
        assert_eq!(c.active_voices(), 0, "keys without a slice make nothing");
    }

    #[test]
    fn a_new_slice_cuts_the_one_before_when_choke_is_on() {
        let mut ch = Chop { mode: Mode::Slice, clip: Some(four_hits()), ..Chop::default() };
        ch.slice_evenly(4);
        let mut c = chopper(ch);
        c.note_on(BASE_NOTE, 1.0);
        run(&mut c, 480);
        c.note_on(BASE_NOTE + 1, 1.0);
        run(&mut c, 2400);
        assert_eq!(c.playing(0), 0);
        assert_eq!(c.playing(1), 1);
    }

    #[test]
    fn the_grid_and_the_even_cut_make_the_slices_they_say() {
        let mut ch = Chop { clip: Some(clip_of(sine(100.0, 2.0))), ..Chop::default() };
        assert_eq!(ch.slice_by_grid(1.0, 120.0), 4);
        assert_eq!(ch.src_bpm, 120.0);
        assert_eq!(ch.slices, vec![0, 24000, 48000, 72000]);
        assert_eq!(ch.slice_by_grid(0.25, 120.0), 16);
        assert_eq!(ch.slice_evenly(8), 8);
        assert_eq!(ch.slice_range(7), Some((84000, 96000)));
        assert_eq!(ch.slice_at(50000), Some(4));
        assert_eq!(ch.slice_by_grid(0.0625, 240.0), MAX_SLICES, "no more than the keys");
    }

    #[test]
    fn synced_slices_follow_the_project_tempo() {
        let mut ch = Chop { mode: Mode::Slice, sync: true, clip: Some(clip_of(sine(300.0, 1.0))), ..Chop::default() };
        ch.slice_evenly(1);
        ch.src_bpm = 60.0;
        let mut c = chopper(ch);
        c.set_tempo(120.0);
        c.note_on(BASE_NOTE, 1.0);
        let x = run(&mut c, 9600);
        assert!(at_hz(&x, 600.0) > 0.4, "twice the tempo plays twice as fast");
        let long = run(&mut c, 48000);
        assert!(rms(&long[19000..]) < 1e-3, "and ends after half a second");
    }

    #[test]
    fn reverse_fades_and_the_part_played_shape_the_sound() {
        let mut ch = Chop { mode: Mode::OneShot, start: 0.25, end: 0.5, clip: Some(clip_of(sine(300.0, 1.0))), ..Chop::default() };
        ch.clamp();
        let mut c = chopper(ch);
        c.note_on(60, 1.0);
        let x = run(&mut c, 24000);
        let used = x.iter().rposition(|v| v.abs() > 1e-4).unwrap() as f32 / RATE;
        assert!((used - 0.25).abs() < 0.01, "a quarter of a second: {used}");
        c.all_off();
        c.chop_mut().fade_in = 0.05;
        c.note_on(60, 1.0);
        let x = run(&mut c, 4800);
        assert!(rms(&x[..300]) < 0.2 * rms(&x[3000..]), "fades in");
        c.all_off();
        c.chop_mut().fade_in = 0.0;
        c.chop_mut().reverse = true;
        c.note_on(60, 1.0);
        let x = run(&mut c, 4800);
        assert!(rms(&x) > 0.3);
        run(&mut c, 20000);
        assert_eq!(c.active_voices(), 0, "a reversed sound ends too");
    }

    #[test]
    fn mono_glides_from_one_pitch_to_the_next_on_one_voice() {
        let mut ch = Chop { mode: Mode::Classic, mono: true, glide: 0.05, loop_mode: Loop::Forward, loop_start: 0.1, loop_end: 0.9, clip: Some(clip_of(sine(300.0, 1.0))), ..Chop::default() };
        ch.clamp();
        let mut c = chopper(ch);
        c.note_on(60, 1.0);
        run(&mut c, 4800);
        c.note_on(72, 1.0);
        assert_eq!(c.active_voices(), 1);
        let x = run(&mut c, 48000);
        assert!(at_hz(&x[..4800], 300.0) > at_hz(&x[..4800], 600.0), "starts at the old pitch");
        assert!(at_hz(&x[40000..], 600.0) > 0.4, "ends at the new one");
        // Letting go of the high key returns to the low one still held.
        c.note_on(60, 1.0);
        c.note_off(72);
        let x = run(&mut c, 48000);
        assert!(at_hz(&x[40000..], 300.0) > 0.4);
        assert_eq!(c.active_voices(), 1);
    }

    #[test]
    fn the_filter_takes_the_highs_off() {
        let mut ch = Chop { mode: Mode::OneShot, filter: FilterKind::Lp, cutoff: 200.0, clip: Some(clip_of(sine(3000.0, 0.5))), ..Chop::default() };
        ch.clamp();
        let mut c = chopper(ch);
        c.note_on(60, 1.0);
        let x = run(&mut c, 9600);
        assert!(rms(&x) < 0.05, "{}", rms(&x));
    }

    #[test]
    fn retiming_changes_the_length_or_the_pitch_alone() {
        let clip = Clip { rate: RATE as u32, left: sine(440.0, 1.0), right: sine(440.0, 1.0) };
        let slower = retimed(&clip, 2.0, 0.0, false);
        assert!((slower.frames() as f32 / clip.frames() as f32 - 2.0).abs() < 0.01);
        let mid = &slower.left[30000..40000];
        assert!(at_hz(mid, 440.0) > 0.3, "{}", at_hz(mid, 440.0));
        let up = retimed(&clip, 1.0, 12.0, false);
        assert_eq!(up.frames(), clip.frames());
        assert!(at_hz(&up.left[10000..20000], 880.0) > 0.3);
        let mut ch = Chop { src_bpm: 120.0, clip: Some(Arc::new(clip)), ..Chop::default() };
        ch.slice_evenly(4);
        ch.use_retimed(slower, 2.0);
        assert_eq!(ch.slices[1], 24000);
        assert_eq!(ch.src_bpm, 60.0);
    }

    #[test]
    fn the_slices_as_a_pattern_follow_the_sound_in_order() {
        let mut ch = Chop { clip: Some(clip_of(sine(100.0, 2.0))), ..Chop::default() };
        ch.slice_by_grid(1.0, 120.0);
        let s = ch.sequence(90.0);
        assert_eq!(s.len(), 4);
        assert_eq!((s[0].0, s[0].2), (0.0, BASE_NOTE));
        assert!((s[1].0 - 1.0).abs() < 1e-9 && (s[3].1 - 1.0).abs() < 1e-9 && s[3].2 == BASE_NOTE + 3);
    }

    #[test]
    fn the_text_keeps_every_setting_and_skips_what_it_cannot_read() {
        let mut ch = Chop { name: "Break".into(), path: "/a/b.wav".into(), mode: Mode::Classic, loop_mode: Loop::PingPong, filter: FilterKind::Hp, reverse: true, mono: true, glide: 0.3, root: 48, src_bpm: 93.5, slices: vec![0, 100, 5000], adsr: Adsr { attack: 0.1, decay: 0.2, sustain: 0.5, release: 0.7 }, ..Chop::default() };
        ch.volume = 0.5;
        let text = ch.to_text();
        let (back, skipped) = Chop::from_text(&text);
        assert_eq!(skipped, 0);
        assert_eq!(back, ch);
        let (_, skipped) = Chop::from_text("mode = banana\nnonsense\nvolume = 2\n");
        assert_eq!(skipped, 2);
        let (c, _) = Chop::from_text("volume = 9\nslices = 5 1 1 3");
        assert_eq!((c.volume, c.slices), (1.5, vec![1, 3, 5]));
    }
}
