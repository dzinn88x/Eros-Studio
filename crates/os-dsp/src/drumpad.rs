// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros DrumPad engine: sixteen pads, each with its own sample and controls (volume, pan, pitch, start / end and
//! fades, ADSR, a state-variable filter, reverse, choke groups, note repeat, an output), played by 32 voices made once.
//! Nothing is allocated, locked or freed while it plays: a kit is handed over whole through [`DrumPad::swap_kit`] and the
//! old one is left for the caller to drop on another thread. Written for Eros Studio.

use std::sync::Arc;

use crate::synth::{Adsr, Env, Stage, Svf};

pub const PADS: usize = 16;
pub const VOICES: usize = 32;
/// The key of pad 1 (pad `n` is key `BASE_NOTE + n`; 36 is the GM kick).
pub const BASE_NOTE: u8 = 36;
/// Outputs a pad can go to: the main one and seven more.
pub const OUTS: usize = 8;

/// A sound a pad plays (decoded, stereo).
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl Clip {
    pub fn frames(&self) -> usize {
        self.left.len().min(self.right.len())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    Off,
    Lp,
    Hp,
    Bp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Off,
    /// An eighth note.
    E8,
    E16,
    E32,
    /// Eighth-note and sixteenth-note triplets.
    T8,
    T16,
}

macro_rules! names {
    ($ty:ty, $($v:path => $s:expr),+ $(,)?) => {
        impl $ty {
            pub const ALL: &'static [$ty] = &[$($v),+];
            pub fn name(self) -> &'static str {
                match self { $($v => $s),+ }
            }
            pub fn of(name: &str) -> Option<$ty> {
                Self::ALL.iter().copied().find(|v| v.name() == name)
            }
        }
    };
}
names!(FilterKind, FilterKind::Off => "off", FilterKind::Lp => "lp", FilterKind::Hp => "hp", FilterKind::Bp => "bp");
names!(Repeat, Repeat::Off => "off", Repeat::E8 => "1/8", Repeat::E16 => "1/16", Repeat::E32 => "1/32", Repeat::T8 => "1/8T", Repeat::T16 => "1/16T");

impl Repeat {
    /// The time between hits, in beats (quarter notes).
    pub fn beats(self) -> Option<f64> {
        match self {
            Repeat::Off => None,
            Repeat::E8 => Some(0.5),
            Repeat::E16 => Some(0.25),
            Repeat::E32 => Some(0.125),
            Repeat::T8 => Some(1.0 / 3.0),
            Repeat::T16 => Some(1.0 / 6.0),
        }
    }
}

/// One pad.
#[derive(Debug, Clone, PartialEq)]
pub struct Pad {
    pub name: String,
    /// Where the sample came from (the kit file keeps this; the engine does not read it).
    pub path: String,
    pub clip: Option<Arc<Clip>>,
    pub volume: f32,
    /// -1 (left) to 1 (right).
    pub pan: f32,
    /// -24 to 24 semitones.
    pub pitch: f32,
    /// The part of the sample played, 0..1 of its length.
    pub start: f32,
    pub end: f32,
    /// Seconds.
    pub fade_in: f32,
    pub fade_out: f32,
    pub adsr: Adsr,
    pub filter: FilterKind,
    pub cutoff: f32,
    pub reso: f32,
    pub reverse: bool,
    /// The choke group this pad belongs to (0: none) and the group that cuts it (0: none).
    pub group: u8,
    pub cut_by: u8,
    /// A new hit cuts this pad's own earlier hits.
    pub cut_itself: bool,
    /// The note-off ends the sound (else it plays on to its end).
    pub gate: bool,
    pub repeat: Repeat,
    /// The output (0: main).
    pub out: u8,
}

impl Default for Pad {
    fn default() -> Pad {
        Pad {
            name: String::new(),
            path: String::new(),
            clip: None,
            volume: 0.8,
            pan: 0.0,
            pitch: 0.0,
            start: 0.0,
            end: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            adsr: Adsr { attack: 0.0, decay: 0.2, sustain: 1.0, release: 0.08 },
            filter: FilterKind::Off,
            cutoff: 8000.0,
            reso: 0.2,
            reverse: false,
            group: 0,
            cut_by: 0,
            cut_itself: true,
            gate: false,
            repeat: Repeat::Off,
            out: 0,
        }
    }
}

/// Sixteen pads.
#[derive(Debug, Clone, PartialEq)]
pub struct Kit {
    pub name: String,
    pub pads: [Pad; PADS],
}

impl Default for Kit {
    fn default() -> Kit {
        Kit { name: String::new(), pads: std::array::from_fn(|_| Pad::default()) }
    }
}

impl Kit {
    pub fn clamp(&mut self) {
        for p in &mut self.pads {
            p.volume = p.volume.clamp(0.0, 2.0);
            p.pan = p.pan.clamp(-1.0, 1.0);
            p.pitch = p.pitch.clamp(-24.0, 24.0);
            p.start = p.start.clamp(0.0, 1.0);
            p.end = p.end.clamp(p.start, 1.0);
            p.fade_in = p.fade_in.clamp(0.0, 5.0);
            p.fade_out = p.fade_out.clamp(0.0, 5.0);
            p.cutoff = p.cutoff.clamp(20.0, 20000.0);
            p.reso = p.reso.clamp(0.0, 1.0);
            p.group = p.group.min(8);
            p.cut_by = p.cut_by.min(8);
            p.out = p.out.min(OUTS as u8 - 1);
        }
    }

    /// The kit as `.edrumkit` text: a line per setting, `pad <n> <setting> = <value>` (samples by path, not their sound).
    pub fn to_text(&self) -> String {
        let mut t = format!("# Eros DrumPad kit (.edrumkit)\nformat = 1\nname = {}\n", self.name);
        let d = Pad::default();
        for (i, p) in self.pads.iter().enumerate() {
            let mut line = |k: &str, v: String| t += &format!("pad {} {k} = {v}\n", i + 1);
            if !p.path.is_empty() {
                line("sample", p.path.clone());
            }
            if !p.name.is_empty() {
                line("name", p.name.clone());
            }
            macro_rules! num {
                ($f:ident, $k:expr) => {
                    if p.$f != d.$f {
                        line($k, p.$f.to_string());
                    }
                };
            }
            num!(volume, "volume");
            num!(pan, "pan");
            num!(pitch, "pitch");
            num!(start, "start");
            num!(end, "end");
            num!(fade_in, "fade_in");
            num!(fade_out, "fade_out");
            num!(cutoff, "cutoff");
            num!(reso, "reso");
            num!(group, "group");
            num!(cut_by, "cut_by");
            num!(out, "out");
            if p.adsr != d.adsr {
                line("adsr", format!("{} {} {} {}", p.adsr.attack, p.adsr.decay, p.adsr.sustain, p.adsr.release));
            }
            if p.filter != d.filter {
                line("filter", p.filter.name().into());
            }
            if p.repeat != d.repeat {
                line("repeat", p.repeat.name().into());
            }
            for (name, v, dv) in [("reverse", p.reverse, d.reverse), ("cut_itself", p.cut_itself, d.cut_itself), ("gate", p.gate, d.gate)] {
                if v != dv {
                    line(name, v.to_string());
                }
            }
        }
        t
    }

    /// Reads `.edrumkit` text (the samples are not loaded: the pads hold their paths). The number of lines it could not
    /// read goes with it.
    pub fn from_text(text: &str) -> (Kit, usize) {
        let mut k = Kit::default();
        let mut skipped = 0;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Some((lhs, v)) = line.split_once('=') else {
                skipped += 1;
                continue;
            };
            let (lhs, v) = (lhs.trim(), v.trim());
            let w: Vec<&str> = lhs.split_whitespace().collect();
            let ok = match w.as_slice() {
                ["format"] => true,
                ["name"] => {
                    k.name = v.into();
                    true
                }
                ["pad", n, key] => n.parse::<usize>().ok().filter(|n| (1..=PADS).contains(n)).is_some_and(|n| set_field(&mut k.pads[n - 1], key, v)),
                _ => false,
            };
            skipped += usize::from(!ok);
        }
        k.clamp();
        (k, skipped)
    }
}

fn set_field(p: &mut Pad, key: &str, v: &str) -> bool {
    let f = |s: &str| s.parse::<f32>().ok();
    let b = |s: &str| s.parse::<bool>().ok();
    match key {
        "sample" => p.path = v.into(),
        "name" => p.name = v.into(),
        "volume" => return f(v).map(|x| p.volume = x).is_some(),
        "pan" => return f(v).map(|x| p.pan = x).is_some(),
        "pitch" => return f(v).map(|x| p.pitch = x).is_some(),
        "start" => return f(v).map(|x| p.start = x).is_some(),
        "end" => return f(v).map(|x| p.end = x).is_some(),
        "fade_in" => return f(v).map(|x| p.fade_in = x).is_some(),
        "fade_out" => return f(v).map(|x| p.fade_out = x).is_some(),
        "cutoff" => return f(v).map(|x| p.cutoff = x).is_some(),
        "reso" => return f(v).map(|x| p.reso = x).is_some(),
        "group" => return v.parse().ok().map(|x| p.group = x).is_some(),
        "cut_by" => return v.parse().ok().map(|x| p.cut_by = x).is_some(),
        "out" => return v.parse().ok().map(|x| p.out = x).is_some(),
        "adsr" => {
            let w: Vec<f32> = v.split_whitespace().filter_map(f).collect();
            if w.len() != 4 {
                return false;
            }
            p.adsr = Adsr { attack: w[0], decay: w[1], sustain: w[2], release: w[3] };
        }
        "filter" => return FilterKind::of(v).map(|x| p.filter = x).is_some(),
        "repeat" => return Repeat::of(v).map(|x| p.repeat = x).is_some(),
        "reverse" => return b(v).map(|x| p.reverse = x).is_some(),
        "cut_itself" => return b(v).map(|x| p.cut_itself = x).is_some(),
        "gate" => return b(v).map(|x| p.gate = x).is_some(),
        _ => return false,
    }
    true
}

#[derive(Clone, Copy)]
struct Voice {
    on: bool,
    pad: u8,
    key: u8,
    vel: f32,
    /// Position in the clip, in its frames, and the step per output frame.
    pos: f64,
    step: f64,
    env: Env,
    held: bool,
    /// Frames played, and the frame the part ends at (for the fades).
    age: u64,
    killing: bool,
    kill: f32,
    fil: [Svf; 2],
}

const IDLE: Voice = Voice { on: false, pad: 0, key: 0, vel: 0.0, pos: 0.0, step: 0.0, env: Env::OFF, held: false, age: 0, killing: false, kill: 1.0, fil: [Svf { s1: 0.0, s2: 0.0 }; 2] };

pub struct DrumPad {
    rate: f32,
    bpm: f32,
    pub gain: f32,
    kit: Box<Kit>,
    voices: [Voice; VOICES],
    /// Pads held with a note repeat: the velocity, and the frames until the next hit.
    repeating: [Option<(f32, f64)>; PADS],
    clock: u64,
}

impl DrumPad {
    pub fn new(rate: f32) -> DrumPad {
        DrumPad { rate, bpm: 120.0, gain: 0.8, kit: Box::default(), voices: [IDLE; VOICES], repeating: [None; PADS], clock: 0 }
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.max(8000.0);
    }

    pub fn set_tempo(&mut self, bpm: f32) {
        if bpm > 10.0 {
            self.bpm = bpm;
        }
    }

    pub fn kit(&self) -> &Kit {
        &self.kit
    }

    /// The pad settings the audio thread may change each block without a swap (volume, pan, pitch from the host's
    /// parameters).
    pub fn kit_mut(&mut self) -> &mut Kit {
        &mut self.kit
    }

    /// Takes `other` as the kit and leaves the old one in its place for the caller to drop later (on another thread).
    pub fn swap_kit(&mut self, other: &mut Box<Kit>) {
        std::mem::swap(&mut self.kit, other);
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.on).count()
    }

    /// How many voices play pad `pad`.
    pub fn playing(&self, pad: usize) -> usize {
        self.voices.iter().filter(|v| v.on && usize::from(v.pad) == pad).count()
    }

    pub fn all_off(&mut self) {
        self.voices = [IDLE; VOICES];
        self.repeating = [None; PADS];
    }

    /// Plays pad `pad` at velocity `vel` (0..1); with a note repeat set it goes on until the note-off.
    pub fn trigger(&mut self, pad: usize, key: u8, vel: f32) {
        if !self.start_voice(pad, key, vel) {
            return;
        }
        if let Some(beats) = self.kit.pads[pad].repeat.beats() {
            let frames = beats * 60.0 / f64::from(self.bpm) * f64::from(self.rate);
            self.repeating[pad] = Some((vel, frames));
        }
    }

    /// One hit of a pad; false when there is nothing to play.
    fn start_voice(&mut self, pad: usize, key: u8, vel: f32) -> bool {
        if pad >= PADS {
            return false;
        }
        let p = &self.kit.pads[pad];
        let Some(clip) = p.clip.as_ref().filter(|c| c.frames() > 1) else { return false };
        // Choke: the pad's own earlier hits, and the pads the group cuts.
        let (group, cut_itself) = (p.group, p.cut_itself);
        for v in self.voices.iter_mut().filter(|v| v.on && !v.killing) {
            let other = &self.kit.pads[usize::from(v.pad)];
            if (usize::from(v.pad) == pad && cut_itself) || (group != 0 && usize::from(v.pad) != pad && other.cut_by == group) {
                v.killing = true;
            }
        }
        let n = clip.frames() as f64;
        let (a, z) = (f64::from(p.start) * n, f64::from(p.end) * n);
        if z - a < 2.0 {
            return false;
        }
        let step = 2f64.powf(f64::from(p.pitch) / 12.0) * f64::from(clip.rate) / f64::from(self.rate);
        let pos = if p.reverse { z - 1.0 } else { a };
        self.clock += 1;
        let slot = self.voices.iter().position(|v| !v.on).unwrap_or_else(|| self.voices.iter().enumerate().min_by_key(|(_, v)| v.age).map_or(0, |(i, _)| i));
        self.voices[slot] = Voice { on: true, pad: pad as u8, key, vel: vel.clamp(0.0, 1.0), pos, step, env: Env { stage: Stage::Attack, v: 0.0 }, held: true, age: self.clock, killing: false, kill: 1.0, fil: [Svf::default(); 2] };
        true
    }

    pub fn note_on(&mut self, key: u8, vel: f32) {
        if (BASE_NOTE..BASE_NOTE + PADS as u8).contains(&key) {
            self.trigger(usize::from(key - BASE_NOTE), key, vel);
        }
    }

    pub fn note_off(&mut self, key: u8) {
        if !(BASE_NOTE..BASE_NOTE + PADS as u8).contains(&key) {
            return;
        }
        let pad = usize::from(key - BASE_NOTE);
        self.repeating[pad] = None;
        if self.kit.pads[pad].gate {
            for v in self.voices.iter_mut().filter(|v| v.on && v.key == key && v.held) {
                v.held = false;
                v.env.stage = Stage::Release;
            }
        }
    }

    /// Adds `l.len()` frames of every output into `outs` (L0, R0, L1, R1, ...; all the same length, which is that of
    /// `l`... of the first). Pads whose output is not among them go to the main one.
    pub fn render(&mut self, outs: &mut [&mut [f32]]) {
        let frames = outs.first().map_or(0, |o| o.len());
        let mut at = 0;
        while at < frames {
            // Up to the next note-repeat hit.
            let mut n = frames - at;
            for (_, left) in self.repeating.iter().flatten() {
                n = n.min((left.ceil() as usize).max(1));
            }
            self.chunk(outs, at, at + n);
            at += n;
            for pad in 0..PADS {
                if let Some((vel, left)) = &mut self.repeating[pad] {
                    *left -= n as f64;
                    if *left <= 0.0 {
                        let vel = *vel;
                        let beats = self.kit.pads[pad].repeat.beats();
                        self.start_voice(pad, BASE_NOTE + pad as u8, vel);
                        match (beats, &mut self.repeating[pad]) {
                            (Some(b), Some((_, l))) => *l += b * 60.0 / f64::from(self.bpm) * f64::from(self.rate),
                            (None, r) => *r = None,
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    fn chunk(&mut self, outs: &mut [&mut [f32]], from: usize, to: usize) {
        let rate = self.rate;
        let used = outs.len() / 2;
        let kill_fall = (-6.9 / (0.005 * rate)).exp();
        let gain = self.gain;
        for v in self.voices.iter_mut().filter(|v| v.on) {
            let pad = &self.kit.pads[usize::from(v.pad)];
            let Some(clip) = pad.clip.as_ref() else {
                v.on = false;
                continue;
            };
            let n = clip.frames() as f64;
            let (a, z) = (f64::from(pad.start) * n, f64::from(pad.end) * n);
            let o = if usize::from(pad.out) < used { usize::from(pad.out) } else { 0 };
            let (pl, pr) = {
                let t = (pad.pan.clamp(-1.0, 1.0) + 1.0) * 0.25 * std::f32::consts::PI;
                (t.cos(), t.sin())
            };
            let amp = pad.volume * v.vel * gain * std::f32::consts::SQRT_2;
            let fade_in = (pad.fade_in * rate).max(0.0);
            let fade_out_s = f64::from(pad.fade_out * rate) * v.step;
            let (g, k) = {
                let g = (std::f32::consts::PI * (pad.cutoff / rate).min(0.49)).tan();
                (g, 2.0 - 1.96 * pad.reso)
            };
            for i in from..to {
                let inside = if pad.reverse { v.pos > a } else { v.pos < z - 1.0 };
                if !inside {
                    v.on = false;
                    break;
                }
                let ip = v.pos.floor();
                let fr = (v.pos - ip) as f32;
                let (i0, i1) = (ip as usize, (ip as usize + 1).min(clip.frames() - 1));
                let mut sl = clip.left[i0] + (clip.left[i1] - clip.left[i0]) * fr;
                let mut sr = clip.right[i0] + (clip.right[i1] - clip.right[i0]) * fr;
                if pad.filter != FilterKind::Off {
                    let pick = |o: crate::synth::Outs| match pad.filter {
                        FilterKind::Lp => o.lp,
                        FilterKind::Hp => o.hp,
                        _ => o.bp,
                    };
                    sl = pick(v.fil[0].run(sl, g, k));
                    sr = pick(v.fil[1].run(sr, g, k));
                }
                let mut e = v.env.step(&pad.adsr, rate);
                // One-shot pads hold their sound to its end.
                if !pad.gate && v.env.stage == Stage::Sustain {
                    e = pad.adsr.sustain;
                }
                let played = if pad.reverse { z - v.pos } else { v.pos - a };
                let left = if pad.reverse { v.pos - a } else { z - v.pos };
                let mut f = 1.0f32;
                if fade_in > 0.0 {
                    f *= ((played / (f64::from(fade_in) * v.step)) as f32).min(1.0);
                }
                if fade_out_s > 0.0 {
                    f *= ((left / fade_out_s) as f32).min(1.0);
                }
                if v.killing {
                    v.kill *= kill_fall;
                    if v.kill < 1.0e-3 {
                        v.on = false;
                        break;
                    }
                }
                let s = amp * e * f * v.kill;
                outs[2 * o][i] += sl * s * pl;
                outs[2 * o + 1][i] += sr * s * pr;
                if pad.reverse {
                    v.pos -= v.step;
                } else {
                    v.pos += v.step;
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

    /// A clip of a sine at `hz`, `secs` long (a made-up drum hit).
    fn clip(hz: f32, secs: f32) -> Arc<Clip> {
        let n = (RATE * secs) as usize;
        let x: Vec<f32> = (0..n).map(|i| (std::f32::consts::TAU * hz * i as f32 / RATE).sin() * 0.8).collect();
        Arc::new(Clip { rate: RATE as u32, left: x.clone(), right: x })
    }

    fn kit() -> Box<Kit> {
        let mut k = Box::<Kit>::default();
        for (i, hz) in [100.0, 200.0, 400.0].into_iter().enumerate() {
            k.pads[i].clip = Some(clip(hz, 0.5));
        }
        k
    }

    fn engine() -> DrumPad {
        let mut d = DrumPad::new(RATE);
        d.swap_kit(&mut kit());
        d
    }

    fn run(d: &mut DrumPad, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
        d.render(&mut [&mut l, &mut r]);
        (l, r)
    }

    fn energy(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum()
    }

    /// Strength of `hz` in `x`.
    fn at_hz(x: &[f32], hz: f32) -> f32 {
        let (mut c, mut s) = (0.0f32, 0.0f32);
        for (i, v) in x.iter().enumerate() {
            let w = std::f32::consts::TAU * hz * i as f32 / RATE;
            c += v * w.cos();
            s += v * w.sin();
        }
        2.0 * (c * c + s * s).sqrt() / x.len() as f32
    }

    #[test]
    fn a_pad_plays_its_sample_to_the_end_and_the_voice_is_freed() {
        let mut d = engine();
        d.note_on(BASE_NOTE + 1, 1.0);
        assert_eq!(d.playing(1), 1);
        let (l, _) = run(&mut d, 4800);
        assert!(at_hz(&l, 200.0) > 0.3 && at_hz(&l, 100.0) < 0.05);
        run(&mut d, 24000);
        assert_eq!(d.active_voices(), 0, "the sample ended");
        // An empty pad and a key outside the pads make nothing.
        d.note_on(BASE_NOTE + 5, 1.0);
        d.note_on(10, 1.0);
        assert_eq!(d.active_voices(), 0);
    }

    #[test]
    fn volume_pan_pitch_and_velocity_do_what_they_say() {
        let mut d = engine();
        d.kit_mut().pads[0].pan = 1.0;
        d.note_on(BASE_NOTE, 1.0);
        let (l, r) = run(&mut d, 4800);
        assert!(energy(&r) > 100.0 * energy(&l), "panned right");
        d.all_off();
        d.kit_mut().pads[0].pan = 0.0;
        d.kit_mut().pads[0].pitch = 12.0;
        d.note_on(BASE_NOTE, 1.0);
        let (l, _) = run(&mut d, 4800);
        assert!(at_hz(&l, 200.0) > 0.3 && at_hz(&l, 100.0) < 0.05, "an octave up");
        d.all_off();
        d.kit_mut().pads[0].pitch = 0.0;
        d.note_on(BASE_NOTE, 0.25);
        let (soft, _) = run(&mut d, 4800);
        d.all_off();
        d.note_on(BASE_NOTE, 1.0);
        let (loud, _) = run(&mut d, 4800);
        assert!((energy(&loud) / energy(&soft) - 16.0).abs() < 2.0, "velocity scales the level");
    }

    #[test]
    fn start_end_reverse_and_fades_shape_the_part_played() {
        let mut d = engine();
        let mut k = Box::new(d.kit().clone());
        k.pads[0].start = 0.25;
        k.pads[0].end = 0.5;
        d.swap_kit(&mut k);
        d.note_on(BASE_NOTE, 1.0);
        let (l, _) = run(&mut d, 24000);
        let used = l.iter().rposition(|v| v.abs() > 1e-4).unwrap() as f32 / RATE;
        assert!((used - 0.125).abs() < 0.01, "a quarter of 0.5 s: {used}");
        // Fade in: the first frames are quiet.
        d.all_off();
        d.kit_mut().pads[0].start = 0.0;
        d.kit_mut().pads[0].end = 1.0;
        d.kit_mut().pads[0].fade_in = 0.05;
        d.note_on(BASE_NOTE, 1.0);
        let (l, _) = run(&mut d, 4800);
        assert!(l[..200].iter().all(|v| v.abs() < 0.05) && l[3000..3200].iter().any(|v| v.abs() > 0.4));
        // Reverse plays the last frames first: the sample's end is a rising sine's... check by comparing with reading backwards.
        d.all_off();
        d.kit_mut().pads[0].fade_in = 0.0;
        d.kit_mut().pads[0].reverse = true;
        d.note_on(BASE_NOTE, 1.0);
        let (l, _) = run(&mut d, 2400);
        let c = d.kit().pads[0].clip.clone().unwrap();
        let n = c.frames();
        let expect = c.left[n - 1 - 1000];
        let got = l[1000] / 0.64;
        assert!((got - expect).abs() < 0.05, "{got} {expect}");
    }

    #[test]
    fn choke_groups_and_cut_itself() {
        let mut d = engine();
        // Pads 1 and 2: a closed hat (group 1) cuts the open one (cut by 1).
        d.kit_mut().pads[0].group = 1;
        d.kit_mut().pads[1].cut_by = 1;
        d.note_on(BASE_NOTE + 1, 1.0);
        run(&mut d, 480);
        d.note_on(BASE_NOTE, 1.0);
        run(&mut d, 480);
        assert_eq!(d.playing(1), 0, "the group cut it (after a few ms)");
        assert_eq!(d.playing(0), 1);
        // Cut itself: a second hit leaves one voice; with it off there are two.
        d.note_on(BASE_NOTE, 1.0);
        run(&mut d, 480);
        assert_eq!(d.playing(0), 1);
        d.kit_mut().pads[0].cut_itself = false;
        d.note_on(BASE_NOTE, 1.0);
        assert_eq!(d.playing(0), 2);
    }

    #[test]
    fn adsr_and_gate_release_on_note_off_and_the_filter_darkens() {
        let mut d = engine();
        d.kit_mut().pads[0].gate = true;
        d.kit_mut().pads[0].adsr.release = 0.01;
        d.note_on(BASE_NOTE, 1.0);
        run(&mut d, 2400);
        d.note_off(BASE_NOTE);
        run(&mut d, 4800);
        assert_eq!(d.active_voices(), 0, "released and gone");
        // A low-pass well below the sine shuts it.
        d.kit_mut().pads[0].gate = false;
        d.kit_mut().pads[2].filter = FilterKind::Lp;
        d.kit_mut().pads[2].cutoff = 100.0;
        d.note_on(BASE_NOTE + 2, 1.0);
        let (l, _) = run(&mut d, 4800);
        let mut open = engine();
        open.note_on(BASE_NOTE + 2, 1.0);
        let (o, _) = run(&mut open, 4800);
        assert!(energy(&l) < energy(&o) * 0.1, "{} vs {}", energy(&l), energy(&o));
    }

    #[test]
    fn note_repeat_retriggers_at_the_rate_while_held() {
        let mut d = engine();
        d.set_tempo(120.0);
        d.kit_mut().pads[0].repeat = Repeat::E16;
        d.kit_mut().pads[0].gate = true;
        d.kit_mut().pads[0].adsr.release = 0.002;
        d.kit_mut().pads[0].end = 0.04;
        d.note_on(BASE_NOTE, 1.0);
        // A sixteenth at 120 bpm is 6000 frames: four hits in 24000 frames (the first plus three).
        let mut hits = 0;
        let (l, _) = run(&mut d, 24000);
        let mut quiet = true;
        for w in l.chunks(100) {
            let loud = w.iter().any(|v| v.abs() > 0.1);
            if loud && quiet {
                hits += 1;
            }
            quiet = !loud;
        }
        assert!(hits >= 4, "{hits}");
        d.note_off(BASE_NOTE);
        run(&mut d, 12000);
        let (l, _) = run(&mut d, 12000);
        assert!(energy(&l) == 0.0, "no more hits after the note-off");
    }

    #[test]
    fn outputs_split_and_polyphony_steals_the_oldest() {
        let mut d = engine();
        d.kit_mut().pads[1].out = 2;
        d.note_on(BASE_NOTE + 1, 1.0);
        let (mut l0, mut r0, mut l1, mut r1, mut l2, mut r2) = (vec![0.0; 2400], vec![0.0; 2400], vec![0.0; 2400], vec![0.0; 2400], vec![0.0; 2400], vec![0.0; 2400]);
        d.render(&mut [&mut l0, &mut r0, &mut l1, &mut r1, &mut l2, &mut r2]);
        assert!(energy(&l0) == 0.0 && energy(&l1) == 0.0 && energy(&l2) > 1.0, "only output 3 (index 2) has it");
        // With fewer outputs than the pad asks for, it plays on the main one.
        d.all_off();
        d.note_on(BASE_NOTE + 1, 1.0);
        let (l, _) = run(&mut d, 2400);
        assert!(energy(&l) > 1.0);
        // More hits than voices: no more than VOICES play.
        d.all_off();
        d.kit_mut().pads[0].cut_itself = false;
        for _ in 0..VOICES + 8 {
            d.note_on(BASE_NOTE, 1.0);
        }
        assert_eq!(d.active_voices(), VOICES);
    }

    #[test]
    fn a_kit_round_trips_as_text_and_skips_what_it_cannot_read() {
        let mut k = Kit { name: "Test".into(), ..Kit::default() };
        k.pads[0].path = "/s/kick one.wav".into();
        k.pads[0].name = "Kick".into();
        k.pads[0].pitch = -3.5;
        k.pads[0].reverse = true;
        k.pads[0].filter = FilterKind::Hp;
        k.pads[0].repeat = Repeat::T16;
        k.pads[0].adsr = Adsr { attack: 0.01, decay: 0.2, sustain: 0.5, release: 0.3 };
        k.pads[7].group = 2;
        k.pads[7].cut_itself = false;
        let (back, skipped) = Kit::from_text(&k.to_text());
        assert_eq!((skipped, &back), (0, &k));
        let (_, skipped) = Kit::from_text("format = 1\nnonsense\npad 99 volume = 1\npad 1 volume = x\npad 1 volume = 0.5\n");
        assert_eq!(skipped, 3);
    }
}
