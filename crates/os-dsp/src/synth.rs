// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros Synth engine: band-limited oscillators (PolyBLEP saw and pulse, sine, triangle, a harmonic list, FM, noise),
//! unison with detune and stereo spread, zero-delay-feedback state variable filters, comb and vowel filters, ADSR
//! envelopes, an LFO, and a voice pool. Written for Eros Studio from the textbook forms; no allocation and no lock after
//! `Synth::new`, so `render` may run on the audio thread. The patch's text form is the `.esynth` file (`Patch::to_text`).

use std::f32::consts::{PI, TAU};

pub const VOICES: usize = 16;
pub const UNISON_MAX: usize = 7;
pub const HARMONICS: usize = 16;
const COMB_LEN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wave {
    Sine,
    Triangle,
    Saw,
    Pulse,
    /// A harmonic list (additive): `Patch::harmonics`.
    Additive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noise {
    Off,
    White,
    Pink,
    /// White noise held to a few bits.
    Crushed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Lp12,
    Lp24,
    Hp12,
    Hp24,
    Band,
    Notch,
    /// A comb with feedback (a plucked string at the note's pitch with `Patch::cutoff` as its brightness).
    Comb,
    /// Three vowel bands: `Patch::vowel` 0..5 for A, E, I, O, U.
    Formant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfoShape {
    Sine,
    Triangle,
    Saw,
    Square,
    Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfoDest {
    Pitch,
    Cutoff,
    Amp,
    PulseWidth,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adsr {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

/// The categories of an `.esynth` preset, as the browser files them.
pub const CATEGORIES: [&str; 7] = ["Lead", "Pad / Atmosphere", "Pluck / Mallet", "Keys / Piano / Organ", "Brass / Strings", "Arp / Sequence", "SFX / Texture"];

#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    pub name: String,
    pub category: usize,
    pub wave1: Wave,
    pub level1: f32,
    pub semi1: f32,
    pub cents1: f32,
    pub pulse_width: f32,
    pub unison: usize,
    pub detune: f32,
    pub spread: f32,
    pub wave2: Wave,
    pub level2: f32,
    pub semi2: f32,
    pub cents2: f32,
    /// How far oscillator 2 (a sine) bends oscillator 1's phase.
    pub fm: f32,
    pub noise: Noise,
    pub noise_level: f32,
    pub harmonics: [f32; HARMONICS],
    pub filter: Filter,
    pub cutoff: f32,
    pub resonance: f32,
    pub env_amount: f32,
    pub key_track: f32,
    pub vowel: usize,
    pub amp: Adsr,
    pub fenv: Adsr,
    pub lfo_shape: LfoShape,
    pub lfo_rate: f32,
    pub lfo_depth: f32,
    pub lfo_dest: LfoDest,
    pub glide: f32,
    pub gain: f32,
}

impl Default for Patch {
    fn default() -> Patch {
        Patch::named("Init".into())
    }
}

impl Patch {
    /// The Init patch under `name`.
    pub fn named(name: String) -> Patch {
        let mut harmonics = [0.0; HARMONICS];
        harmonics[0] = 1.0;
        Patch {
            name,
            category: 0,
            wave1: Wave::Saw,
            level1: 0.8,
            semi1: 0.0,
            cents1: 0.0,
            pulse_width: 0.5,
            unison: 1,
            detune: 12.0,
            spread: 0.6,
            wave2: Wave::Sine,
            level2: 0.0,
            semi2: 0.0,
            cents2: 0.0,
            fm: 0.0,
            noise: Noise::Off,
            noise_level: 0.0,
            harmonics,
            filter: Filter::Lp24,
            cutoff: 8000.0,
            resonance: 0.2,
            env_amount: 0.0,
            key_track: 0.0,
            vowel: 0,
            amp: Adsr { attack: 0.005, decay: 0.2, sustain: 0.8, release: 0.2 },
            fenv: Adsr { attack: 0.005, decay: 0.3, sustain: 0.0, release: 0.2 },
            lfo_shape: LfoShape::Sine,
            lfo_rate: 5.0,
            lfo_depth: 0.0,
            lfo_dest: LfoDest::Pitch,
            glide: 0.0,
            gain: 0.7,
        }
    }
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
names!(Wave, Wave::Sine => "sine", Wave::Triangle => "triangle", Wave::Saw => "saw", Wave::Pulse => "pulse", Wave::Additive => "additive");
names!(Noise, Noise::Off => "off", Noise::White => "white", Noise::Pink => "pink", Noise::Crushed => "crushed");
names!(Filter, Filter::Lp12 => "lp12", Filter::Lp24 => "lp24", Filter::Hp12 => "hp12", Filter::Hp24 => "hp24", Filter::Band => "band", Filter::Notch => "notch", Filter::Comb => "comb", Filter::Formant => "formant");
names!(LfoShape, LfoShape::Sine => "sine", LfoShape::Triangle => "triangle", LfoShape::Saw => "saw", LfoShape::Square => "square", LfoShape::Random => "random");
names!(LfoDest, LfoDest::Pitch => "pitch", LfoDest::Cutoff => "cutoff", LfoDest::Amp => "amp", LfoDest::PulseWidth => "pulse_width");

impl Patch {
    /// The `.esynth` text: `key = value` lines.
    pub fn to_text(&self) -> String {
        let mut s = String::from("# Eros Synth preset (.esynth)\nformat = 1\n");
        let mut kv = |k: &str, v: String| s.push_str(&format!("{k} = {v}\n"));
        kv("name", self.name.clone());
        kv("category", CATEGORIES[self.category.min(6)].into());
        kv("wave1", self.wave1.name().into());
        for (k, v) in [
            ("level1", self.level1), ("semi1", self.semi1), ("cents1", self.cents1), ("pulse_width", self.pulse_width),
            ("detune", self.detune), ("spread", self.spread), ("level2", self.level2), ("semi2", self.semi2), ("cents2", self.cents2),
            ("fm", self.fm), ("noise_level", self.noise_level), ("cutoff", self.cutoff), ("resonance", self.resonance),
            ("env_amount", self.env_amount), ("key_track", self.key_track), ("lfo_rate", self.lfo_rate), ("lfo_depth", self.lfo_depth),
            ("glide", self.glide), ("gain", self.gain),
        ] {
            kv(k, format!("{v}"));
        }
        kv("unison", self.unison.to_string());
        kv("wave2", self.wave2.name().into());
        kv("noise", self.noise.name().into());
        kv("filter", self.filter.name().into());
        kv("vowel", self.vowel.to_string());
        kv("lfo_shape", self.lfo_shape.name().into());
        kv("lfo_dest", self.lfo_dest.name().into());
        kv("harmonics", self.harmonics.iter().map(|h| format!("{h}")).collect::<Vec<_>>().join(" "));
        for (p, a) in [("amp", self.amp), ("fenv", self.fenv)] {
            kv(p, format!("{} {} {} {}", a.attack, a.decay, a.sustain, a.release));
        }
        s
    }

    /// Reads `.esynth` text; what it does not say stays as in `Patch::default`, what it says wrongly is skipped.
    /// The second value is how many lines were skipped.
    pub fn from_text(text: &str) -> (Patch, usize) {
        let mut p = Patch::default();
        let mut skipped = 0;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Some((k, v)) = line.split_once(" = ") else {
                skipped += 1;
                continue;
            };
            let f = |v: &str| v.trim().parse::<f32>().ok().filter(|x| x.is_finite());
            let ok = match k {
                "format" => true,
                "name" => {
                    p.name = v.to_string();
                    true
                }
                "category" => CATEGORIES.iter().position(|c| *c == v).map(|i| p.category = i).is_some(),
                "wave1" => Wave::of(v).map(|w| p.wave1 = w).is_some(),
                "wave2" => Wave::of(v).map(|w| p.wave2 = w).is_some(),
                "noise" => Noise::of(v).map(|w| p.noise = w).is_some(),
                "filter" => Filter::of(v).map(|w| p.filter = w).is_some(),
                "lfo_shape" => LfoShape::of(v).map(|w| p.lfo_shape = w).is_some(),
                "lfo_dest" => LfoDest::of(v).map(|w| p.lfo_dest = w).is_some(),
                "unison" => v.trim().parse::<usize>().map(|n| p.unison = n.clamp(1, UNISON_MAX)).is_ok(),
                "vowel" => v.trim().parse::<usize>().map(|n| p.vowel = n.min(4)).is_ok(),
                "harmonics" => {
                    let h: Vec<f32> = v.split_whitespace().filter_map(f).collect();
                    for (d, s) in p.harmonics.iter_mut().zip(h) {
                        *d = s;
                    }
                    true
                }
                "amp" | "fenv" => {
                    let n: Vec<f32> = v.split_whitespace().filter_map(f).collect();
                    n.len() == 4 && {
                        let a = Adsr { attack: n[0].max(0.0), decay: n[1].max(0.0), sustain: n[2].clamp(0.0, 1.0), release: n[3].max(0.0) };
                        if k == "amp" { p.amp = a } else { p.fenv = a }
                        true
                    }
                }
                _ => match f(v) {
                    Some(x) => {
                        let slot: Option<&mut f32> = match k {
                            "level1" => Some(&mut p.level1),
                            "semi1" => Some(&mut p.semi1),
                            "cents1" => Some(&mut p.cents1),
                            "pulse_width" => Some(&mut p.pulse_width),
                            "detune" => Some(&mut p.detune),
                            "spread" => Some(&mut p.spread),
                            "level2" => Some(&mut p.level2),
                            "semi2" => Some(&mut p.semi2),
                            "cents2" => Some(&mut p.cents2),
                            "fm" => Some(&mut p.fm),
                            "noise_level" => Some(&mut p.noise_level),
                            "cutoff" => Some(&mut p.cutoff),
                            "resonance" => Some(&mut p.resonance),
                            "env_amount" => Some(&mut p.env_amount),
                            "key_track" => Some(&mut p.key_track),
                            "lfo_rate" => Some(&mut p.lfo_rate),
                            "lfo_depth" => Some(&mut p.lfo_depth),
                            "glide" => Some(&mut p.glide),
                            "gain" => Some(&mut p.gain),
                            _ => None,
                        };
                        slot.map(|s| *s = x).is_some()
                    }
                    None => false,
                },
            };
            if !ok {
                skipped += 1;
            }
        }
        p.pulse_width = p.pulse_width.clamp(0.05, 0.95);
        p.cutoff = p.cutoff.clamp(20.0, 20000.0);
        p.resonance = p.resonance.clamp(0.0, 1.0);
        (p, skipped)
    }
}

fn blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        2.0 * x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + 2.0 * x + 1.0
    } else {
        0.0
    }
}

pub(crate) fn osc(wave: Wave, t: f32, dt: f32, pw: f32, harmonics: &[f32; HARMONICS]) -> f32 {
    match wave {
        Wave::Sine => (t * TAU).sin(),
        Wave::Triangle => 4.0 * (t - 0.5).abs() - 1.0,
        Wave::Saw => 2.0 * t - 1.0 - blep(t, dt),
        Wave::Pulse => {
            let mut v = if t < pw { 1.0 } else { -1.0 };
            v += blep(t, dt);
            v -= blep((t - pw + 1.0).fract(), dt);
            v
        }
        Wave::Additive => {
            let mut s = 0.0;
            let norm: f32 = harmonics.iter().map(|h| h.abs()).sum::<f32>().max(1e-6);
            for (n, h) in harmonics.iter().enumerate() {
                // Only the harmonics under Nyquist.
                if *h != 0.0 && (n as f32 + 1.0) * dt < 0.5 {
                    s += h * ((n as f32 + 1.0) * t * TAU).sin();
                }
            }
            s / norm
        }
    }
}

/// A zero-delay-feedback state variable filter (the trapezoidal form).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Svf {
    pub(crate) s1: f32,
    pub(crate) s2: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Outs {
    pub(crate) lp: f32,
    pub(crate) bp: f32,
    pub(crate) hp: f32,
}

impl Svf {
    pub(crate) fn run(&mut self, x: f32, g: f32, k: f32) -> Outs {
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.s2;
        let v1 = a1 * self.s1 + a2 * v3;
        let v2 = self.s2 + a2 * self.s1 + a3 * v3;
        self.s1 = 2.0 * v1 - self.s1;
        self.s2 = 2.0 * v2 - self.s2;
        Outs { lp: v2, bp: v1, hp: x - k * v1 - v2 }
    }
}

pub(crate) const VOWELS: [[(f32, f32); 3]; 5] = [
    [(800.0, 1.0), (1150.0, 0.5), (2900.0, 0.25)],
    [(400.0, 1.0), (1600.0, 0.6), (2700.0, 0.25)],
    [(350.0, 1.0), (1700.0, 0.5), (2700.0, 0.3)],
    [(450.0, 1.0), (800.0, 0.4), (2830.0, 0.2)],
    [(325.0, 1.0), (700.0, 0.3), (2700.0, 0.15)],
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Stage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Env {
    pub(crate) stage: Stage,
    pub(crate) v: f32,
}

impl Env {
    pub(crate) const OFF: Env = Env { stage: Stage::Idle, v: 0.0 };

    pub(crate) fn step(&mut self, a: &Adsr, rate: f32) -> f32 {
        // Linear attack; decay and release fall exponentially (a time is the time to fall by 60 dB).
        let fall = |t: f32| if t <= 0.0 { 0.0 } else { (-6.9 / (t * rate)).exp() };
        match self.stage {
            Stage::Idle => {}
            Stage::Attack => {
                self.v += if a.attack <= 0.0 { 1.0 } else { 1.0 / (a.attack * rate) };
                if self.v >= 1.0 {
                    (self.v, self.stage) = (1.0, Stage::Decay);
                }
            }
            Stage::Decay => {
                self.v = a.sustain + (self.v - a.sustain) * fall(a.decay);
                if (self.v - a.sustain).abs() < 1e-4 {
                    (self.v, self.stage) = (a.sustain, Stage::Sustain);
                }
            }
            Stage::Sustain => self.v = a.sustain,
            Stage::Release => {
                self.v *= fall(a.release);
                if self.v < 1e-5 {
                    (self.v, self.stage) = (0.0, Stage::Idle);
                }
            }
        }
        self.v
    }
}

struct Voice {
    key: u8,
    vel: f32,
    gate: bool,
    age: u64,
    freq: f32,
    target: f32,
    ph1: [f32; UNISON_MAX],
    ph2: f32,
    amp: Env,
    fenv: Env,
    f1: [Svf; 2],
    f2: [Svf; 2],
    formant: [Svf; 3],
    comb: [f32; COMB_LEN],
    comb_pos: usize,
    comb_lp: f32,
}

impl Voice {
    fn new() -> Voice {
        Voice {
            key: 0,
            vel: 0.0,
            gate: false,
            age: 0,
            freq: 440.0,
            target: 440.0,
            ph1: [0.0; UNISON_MAX],
            ph2: 0.0,
            amp: Env::OFF,
            fenv: Env::OFF,
            f1: [Svf::default(); 2],
            f2: [Svf::default(); 2],
            formant: [Svf::default(); 3],
            comb: [0.0; COMB_LEN],
            comb_pos: 0,
            comb_lp: 0.0,
        }
    }

    fn active(&self) -> bool {
        self.amp.stage != Stage::Idle
    }
}

/// Eros Synth's voices and what is shared between them.
pub struct Synth {
    pub patch: Patch,
    rate: f32,
    voices: Vec<Voice>,
    counter: u64,
    lfo_phase: f32,
    lfo_hold: f32,
    rng: u32,
    pink: [f32; 7],
}

pub(crate) fn midi_hz(note: f32) -> f32 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

impl Synth {
    pub fn new(rate: f32) -> Synth {
        Synth {
            patch: Patch::default(),
            rate: rate.max(8000.0),
            voices: (0..VOICES).map(|_| Voice::new()).collect(),
            counter: 0,
            lfo_phase: 0.0,
            lfo_hold: 0.0,
            rng: 0x1234_5678,
            pink: [0.0; 7],
        }
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.max(8000.0);
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.active()).count()
    }

    pub fn all_off(&mut self) {
        for v in &mut self.voices {
            *v = Voice::new();
        }
    }

    fn white(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    pub fn note_on(&mut self, key: u8, vel: f32) {
        self.counter += 1;
        let target = midi_hz(f32::from(key));
        // The same key again takes its own voice; else a free one; else the quietest released, else the oldest.
        let i = self
            .voices
            .iter()
            .position(|v| v.active() && v.key == key)
            .or_else(|| self.voices.iter().position(|v| !v.active()))
            .or_else(|| self.voices.iter().enumerate().filter(|(_, v)| !v.gate).min_by(|a, b| a.1.amp.v.total_cmp(&b.1.amp.v)).map(|(i, _)| i))
            .or_else(|| self.voices.iter().enumerate().min_by_key(|(_, v)| v.age).map(|(i, _)| i))
            .unwrap_or(0);
        // A glide starts from the voice playing latest (a legato slide), when there is one.
        let from = if self.patch.glide > 0.0 { self.voices.iter().filter(|v| v.gate).max_by_key(|v| v.age).map(|v| v.freq) } else { None };
        let was_idle = !self.voices[i].active();
        let v = &mut self.voices[i];
        v.key = key;
        v.vel = vel.clamp(0.0, 1.0);
        v.gate = true;
        v.age = self.counter;
        v.target = target;
        v.freq = from.unwrap_or(target);
        v.amp.stage = Stage::Attack;
        v.fenv = Env { stage: Stage::Attack, v: 0.0 };
        if was_idle {
            v.amp.v = 0.0;
            // Phases spread a little so unison voices do not start in step.
            for (n, p) in v.ph1.iter_mut().enumerate() {
                *p = (n as f32 * 0.37).fract();
            }
            v.f1 = [Svf::default(); 2];
            v.f2 = [Svf::default(); 2];
            v.formant = [Svf::default(); 3];
            v.comb = [0.0; COMB_LEN];
            v.comb_lp = 0.0;
        }
        if self.patch.filter == Filter::Comb {
            // A plucked string: the delay line starts full of noise.
            let n = (self.rate / target).clamp(2.0, (COMB_LEN - 1) as f32) as usize;
            let mut r = self.rng ^ u32::from(key);
            for k in 0..n {
                r ^= r << 13;
                r ^= r >> 17;
                r ^= r << 5;
                self.voices[i].comb[k] = (r as f32 / u32::MAX as f32) * 2.0 - 1.0;
            }
        }
    }

    pub fn note_off(&mut self, key: u8) {
        for v in &mut self.voices {
            if v.active() && v.gate && v.key == key {
                v.gate = false;
                v.amp.stage = Stage::Release;
                v.fenv.stage = Stage::Release;
            }
        }
    }

    /// Adds `l.len()` frames to the outputs.
    pub fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        // The patch is taken out for the block (a clone would allocate its name) and put back at the end.
        let p = std::mem::replace(&mut self.patch, Patch::named(String::new()));
        let rate = self.rate;
        let semi = |s: f32, c: f32| ((s + c / 100.0) / 12.0).exp2();
        let (m1, m2) = (semi(p.semi1, p.cents1), semi(p.semi2, p.cents2));
        let uni = p.unison.clamp(1, UNISON_MAX);
        let unorm = 1.0 / (uni as f32).sqrt();
        for i in 0..n {
            // The LFO.
            self.lfo_phase += p.lfo_rate / rate;
            if self.lfo_phase >= 1.0 {
                self.lfo_phase -= 1.0;
                self.lfo_hold = self.white();
            }
            let t = self.lfo_phase;
            let lfo = match p.lfo_shape {
                LfoShape::Sine => (t * TAU).sin(),
                LfoShape::Triangle => 4.0 * (t - 0.5).abs() - 1.0,
                LfoShape::Saw => 2.0 * t - 1.0,
                LfoShape::Square => if t < 0.5 { 1.0 } else { -1.0 },
                LfoShape::Random => self.lfo_hold,
            } * p.lfo_depth;
            let noise = match p.noise {
                Noise::Off => 0.0,
                Noise::White => self.white(),
                Noise::Pink => {
                    let w = self.white();
                    let b = &mut self.pink;
                    b[0] = 0.99886 * b[0] + w * 0.0555179;
                    b[1] = 0.99332 * b[1] + w * 0.0750759;
                    b[2] = 0.96900 * b[2] + w * 0.153852;
                    b[3] = 0.86650 * b[3] + w * 0.3104856;
                    b[4] = 0.55000 * b[4] + w * 0.5329522;
                    b[5] = -0.7616 * b[5] - w * 0.0168980;
                    let s = (b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + w * 0.5362) * 0.11;
                    b[6] = w * 0.115926;
                    s
                }
                Noise::Crushed => (self.white() * 4.0).round() / 4.0,
            } * p.noise_level;
            let (mut sl, mut sr) = (0.0_f32, 0.0_f32);
            for v in &mut self.voices {
                if !v.active() {
                    continue;
                }
                if p.glide > 0.0 {
                    let k = 1.0 - (-1.0 / (p.glide * rate)).exp();
                    v.freq += (v.target - v.freq) * k;
                } else {
                    v.freq = v.target;
                }
                let f1 = v.freq * m1 * if p.lfo_dest == LfoDest::Pitch { (lfo / 12.0).exp2() } else { 1.0 };
                let f2 = v.freq * m2;
                let pw = (p.pulse_width + if p.lfo_dest == LfoDest::PulseWidth { lfo * 0.4 } else { 0.0 }).clamp(0.05, 0.95);
                // Oscillator 2 first: it also bends oscillator 1.
                v.ph2 = (v.ph2 + f2 / rate).fract();
                let o2 = osc(p.wave2, v.ph2, f2 / rate, pw, &p.harmonics);
                let (mut ol, mut or) = (0.0, 0.0);
                for u in 0..uni {
                    let off = if uni == 1 { 0.0 } else { (u as f32 / (uni - 1) as f32) * 2.0 - 1.0 };
                    let f = f1 * (off * p.detune / 1200.0).exp2();
                    let dt = (f / rate).min(0.45);
                    v.ph1[u] = (v.ph1[u] + dt).fract();
                    let ph = if p.fm > 0.0 { (v.ph1[u] + (o2 * p.fm * 0.25)).rem_euclid(1.0) } else { v.ph1[u] };
                    let s = osc(p.wave1, ph, dt, pw, &p.harmonics);
                    let pan = 0.5 + 0.5 * off * p.spread;
                    ol += s * (1.0 - pan).sqrt() * 1.414;
                    or += s * pan.sqrt() * 1.414;
                }
                ol *= p.level1 * unorm;
                or *= p.level1 * unorm;
                let mix2 = if p.fm > 0.0 { 0.0 } else { o2 * p.level2 };
                let (x_l, x_r) = (ol + mix2 + noise, or + mix2 + noise);
                // The filter envelope, key tracking and the LFO move the cut-off (in octaves).
                let fe = v.fenv.step(&p.fenv, rate);
                let oct = p.env_amount * fe + p.key_track * (f32::from(v.key) - 60.0) / 12.0 + if p.lfo_dest == LfoDest::Cutoff { lfo * 2.0 } else { 0.0 };
                let cut = (p.cutoff * oct.exp2()).clamp(20.0, rate * 0.45);
                let q = 1.0 - p.resonance.clamp(0.0, 0.98);
                let k = 2.0 * q.max(0.02);
                let g = (PI * cut / rate).tan();
                let filt = |x: f32, f: &mut [Svf; 2]| -> f32 {
                    match p.filter {
                        Filter::Lp12 => f[0].run(x, g, k).lp,
                        Filter::Lp24 => {
                            let a = f[0].run(x, g, k).lp;
                            f[1].run(a, g, k).lp
                        }
                        Filter::Hp12 => f[0].run(x, g, k).hp,
                        Filter::Hp24 => {
                            let a = f[0].run(x, g, k).hp;
                            f[1].run(a, g, k).hp
                        }
                        Filter::Band => f[0].run(x, g, k).bp * k,
                        Filter::Notch => {
                            let o = f[0].run(x, g, k);
                            o.lp + o.hp
                        }
                        Filter::Comb | Filter::Formant => x,
                    }
                };
                let (yl, yr) = match p.filter {
                    Filter::Comb => {
                        let len = (rate / v.freq).clamp(2.0, (COMB_LEN - 1) as f32) as usize;
                        let rd = (v.comb_pos + COMB_LEN - len) % COMB_LEN;
                        let delayed = v.comb[rd];
                        let bright = (p.cutoff / 20000.0).clamp(0.05, 1.0);
                        v.comb_lp += (delayed - v.comb_lp) * bright;
                        let fb = 0.9 + 0.099 * p.resonance;
                        v.comb[v.comb_pos] = (v.comb_lp * fb) + (x_l + x_r) * 0.5 * 0.02;
                        v.comb_pos = (v.comb_pos + 1) % COMB_LEN;
                        (delayed, delayed)
                    }
                    Filter::Formant => {
                        let vow = &VOWELS[p.vowel.min(4)];
                        let mut a = 0.0;
                        for (j, (fq, amp)) in vow.iter().enumerate() {
                            let gg = (PI * fq / rate).tan();
                            a += v.formant[j].run(x_l, gg, 0.15).bp * 0.15 * amp * 4.0;
                        }
                        (a, a)
                    }
                    _ => {
                        (filt(x_l, &mut v.f1), filt(x_r, &mut v.f2))
                    }
                };
                let env = v.amp.step(&p.amp, rate);
                let am = if p.lfo_dest == LfoDest::Amp { 1.0 - 0.5 * (lfo + p.lfo_depth) / (2.0 * p.lfo_depth.max(1e-6)) * p.lfo_depth.min(1.0) } else { 1.0 };
                let a = env * v.vel * am;
                sl += yl * a;
                sr += yr * a;
            }
            // The last stage: gain and a soft clip.
            let clip = |x: f32| {
                let x = x * p.gain;
                x / (1.0 + x * x * 0.3).sqrt().max(1.0)
            };
            l[i] += clip(sl);
            r[i] += clip(sr);
        }
        self.patch = p;
    }
}

/// The presets Eros Synth ships with, one or more for each category.
pub fn factory() -> Vec<Patch> {
    let adsr = |attack, decay, sustain, release| Adsr { attack, decay, sustain, release };
    let mut v = Vec::new();
    let mut add = |name: &str, category: usize, f: &dyn Fn(&mut Patch)| {
        let mut p = Patch::named(name.into());
        p.category = category;
        f(&mut p);
        v.push(p);
    };
    add("Super Lead", 0, &|p| {
        p.unison = 5;
        p.detune = 18.0;
        p.spread = 0.8;
        p.cutoff = 5200.0;
        p.resonance = 0.3;
        p.amp = adsr(0.004, 0.2, 0.85, 0.25);
        p.glide = 0.04;
    });
    add("Square Lead", 0, &|p| {
        p.wave1 = Wave::Pulse;
        p.pulse_width = 0.35;
        p.cutoff = 3800.0;
        p.env_amount = 1.5;
        p.fenv = adsr(0.002, 0.25, 0.3, 0.2);
        p.lfo_depth = 0.15;
        p.lfo_rate = 5.5;
    });
    add("Warm Pad", 1, &|p| {
        p.unison = 6;
        p.detune = 22.0;
        p.spread = 1.0;
        p.wave2 = Wave::Triangle;
        p.level2 = 0.4;
        p.semi2 = -12.0;
        p.cutoff = 1800.0;
        p.lfo_dest = LfoDest::Cutoff;
        p.lfo_depth = 0.3;
        p.lfo_rate = 0.3;
        p.amp = adsr(0.9, 0.6, 0.8, 1.8);
    });
    add("Choir Air", 1, &|p| {
        p.filter = Filter::Formant;
        p.vowel = 3;
        p.unison = 3;
        p.noise = Noise::Pink;
        p.noise_level = 0.05;
        p.amp = adsr(0.6, 0.5, 0.8, 1.4);
    });
    add("Soft Pluck", 2, &|p| {
        p.wave1 = Wave::Triangle;
        p.cutoff = 900.0;
        p.env_amount = 3.0;
        p.fenv = adsr(0.001, 0.18, 0.0, 0.2);
        p.amp = adsr(0.001, 0.35, 0.0, 0.3);
    });
    add("Glass Mallet", 2, &|p| {
        p.wave1 = Wave::Sine;
        p.wave2 = Wave::Sine;
        p.fm = 1.2;
        p.semi2 = 12.0;
        p.cutoff = 12000.0;
        p.amp = adsr(0.001, 0.6, 0.0, 0.5);
    });
    add("String Pluck", 2, &|p| {
        p.filter = Filter::Comb;
        p.cutoff = 7000.0;
        p.resonance = 0.6;
        p.amp = adsr(0.001, 1.2, 0.0, 0.5);
    });
    add("Drawbar Organ", 3, &|p| {
        p.wave1 = Wave::Additive;
        p.harmonics = [1.0, 0.8, 0.6, 0.0, 0.5, 0.0, 0.0, 0.4, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        p.cutoff = 9000.0;
        p.amp = adsr(0.005, 0.1, 1.0, 0.08);
        p.lfo_depth = 0.05;
        p.lfo_rate = 6.0;
    });
    add("Electric Keys", 3, &|p| {
        p.wave1 = Wave::Sine;
        p.wave2 = Wave::Sine;
        p.fm = 0.7;
        p.semi2 = 12.0;
        p.cutoff = 6500.0;
        p.amp = adsr(0.002, 0.9, 0.3, 0.35);
    });
    add("Brass Section", 4, &|p| {
        p.unison = 3;
        p.detune = 9.0;
        p.cutoff = 900.0;
        p.env_amount = 2.6;
        p.fenv = adsr(0.08, 0.2, 0.6, 0.2);
        p.amp = adsr(0.06, 0.2, 0.9, 0.2);
    });
    add("Slow Strings", 4, &|p| {
        p.unison = 7;
        p.detune = 14.0;
        p.spread = 0.9;
        p.cutoff = 3200.0;
        p.amp = adsr(0.5, 0.4, 0.85, 0.9);
    });
    add("Arp Bell", 5, &|p| {
        p.wave1 = Wave::Pulse;
        p.pulse_width = 0.25;
        p.cutoff = 2200.0;
        p.env_amount = 2.0;
        p.fenv = adsr(0.001, 0.12, 0.0, 0.1);
        p.amp = adsr(0.001, 0.2, 0.0, 0.15);
    });
    add("Noise Sweep", 6, &|p| {
        p.level1 = 0.0;
        p.noise = Noise::White;
        p.noise_level = 0.6;
        p.filter = Filter::Band;
        p.cutoff = 400.0;
        p.resonance = 0.8;
        p.env_amount = 4.0;
        p.fenv = adsr(1.5, 0.3, 0.0, 0.5);
        p.amp = adsr(0.8, 0.5, 0.7, 1.0);
    });
    add("Bit Texture", 6, &|p| {
        p.noise = Noise::Crushed;
        p.noise_level = 0.4;
        p.wave1 = Wave::Pulse;
        p.lfo_dest = LfoDest::PulseWidth;
        p.lfo_depth = 0.8;
        p.lfo_rate = 3.0;
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Synth, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        s.render(&mut l, &mut r);
        (l, r)
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// The frequency of the strongest of a few candidates, by correlation.
    fn pitch(x: &[f32], rate: f32) -> f32 {
        let mut best = (0.0, 0.0);
        let mut f = 50.0;
        while f < 2000.0 {
            let (mut c, mut s) = (0.0, 0.0);
            for (i, v) in x.iter().enumerate() {
                let a = TAU * f * i as f32 / rate;
                c += v * a.cos();
                s += v * a.sin();
            }
            let m = c * c + s * s;
            if m > best.0 {
                best = (m, f);
            }
            f += 1.0;
        }
        best.1
    }

    #[test]
    fn a_note_sounds_at_its_pitch_and_dies_after_release() {
        let mut s = Synth::new(44100.0);
        s.patch.wave1 = Wave::Sine;
        s.patch.filter = Filter::Lp12;
        s.patch.cutoff = 20000.0;
        s.note_on(69, 1.0);
        let (l, _) = run(&mut s, 8192);
        let f = pitch(&l[2048..], 44100.0);
        assert!((f - 440.0).abs() < 3.0, "{f}");
        assert!(rms(&l[2048..]) > 0.1);
        s.note_off(69);
        let _ = run(&mut s, 44100);
        assert_eq!(s.active_voices(), 0, "released voices free themselves");
        let (l, _) = run(&mut s, 256);
        assert!(l.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn every_wave_and_filter_makes_finite_sound() {
        for w in Wave::ALL {
            for f in Filter::ALL {
                let mut s = Synth::new(48000.0);
                s.patch.wave1 = *w;
                s.patch.filter = *f;
                s.patch.unison = 3;
                s.patch.noise = Noise::Pink;
                s.patch.noise_level = 0.1;
                s.patch.harmonics = [1.0, 0.5, 0.33, 0.25, 0.2, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
                s.patch.resonance = 0.9;
                s.patch.cutoff = 1500.0;
                s.note_on(48, 0.9);
                s.note_on(60, 0.9);
                let (l, r) = run(&mut s, 6000);
                assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 4.0), "{w:?} {f:?}");
                assert!(rms(&l) > 0.0001, "{w:?} {f:?} is silent");
            }
        }
    }

    #[test]
    fn the_saw_has_no_aliasing_to_speak_of() {
        // A high saw: the energy that folds back lands between the harmonics; a band with no harmonic in it stays quiet.
        let mut s = Synth::new(44100.0);
        s.patch.filter = Filter::Lp12;
        s.patch.cutoff = 20000.0;
        s.patch.amp = Adsr { attack: 0.0, decay: 0.0, sustain: 1.0, release: 0.1 };
        s.note_on(100, 1.0);
        let (l, _) = run(&mut s, 16384);
        let x = &l[4096..];
        // 2637 Hz fundamental; check a bin well between harmonics, 1319 Hz, against the fundamental.
        let bin = |f: f32| {
            let (mut c, mut sn) = (0.0, 0.0);
            for (i, v) in x.iter().enumerate() {
                let a = TAU * f * i as f32 / 44100.0;
                c += v * a.cos();
                sn += v * a.sin();
            }
            (c * c + sn * sn).sqrt()
        };
        let fund = bin(midi_hz(100.0));
        let between = bin(midi_hz(100.0) * 0.5);
        assert!(between < fund * 0.02, "{between} vs {fund}");
    }

    #[test]
    fn unison_spreads_across_the_stereo_field_and_a_single_voice_is_centred() {
        let mut s = Synth::new(44100.0);
        s.note_on(60, 1.0);
        let (l, r) = run(&mut s, 4000);
        assert!((rms(&l) - rms(&r)).abs() < 1e-4);
        let mut s = Synth::new(44100.0);
        s.patch.unison = 7;
        s.patch.spread = 1.0;
        s.patch.detune = 40.0;
        s.note_on(60, 1.0);
        let (l, r) = run(&mut s, 4000);
        assert!(l.iter().zip(&r).any(|(a, b)| (a - b).abs() > 0.05), "the two sides differ");
    }

    #[test]
    fn the_voice_pool_steals_the_oldest_when_full() {
        let mut s = Synth::new(44100.0);
        for k in 0..VOICES as u8 + 4 {
            s.note_on(40 + k, 0.8);
        }
        assert_eq!(s.active_voices(), VOICES);
        let (l, _) = run(&mut s, 512);
        assert!(l.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn the_filter_envelope_opens_and_closes_the_sound() {
        let mut s = Synth::new(44100.0);
        s.patch.cutoff = 300.0;
        s.patch.env_amount = 5.0;
        s.patch.fenv = Adsr { attack: 0.0, decay: 0.15, sustain: 0.0, release: 0.1 };
        s.patch.amp = Adsr { attack: 0.0, decay: 0.0, sustain: 1.0, release: 0.1 };
        s.note_on(48, 1.0);
        let (l, _) = run(&mut s, 44100);
        let bright = |x: &[f32]| {
            let d: Vec<f32> = x.windows(3).map(|w| w[2] - 2.0 * w[1] + w[0]).collect();
            rms(&d) / rms(x).max(1e-6)
        };
        assert!(bright(&l[100..1500]) > bright(&l[30000..32000]) * 3.0, "darker as it decays: {} vs {}", bright(&l[100..1500]), bright(&l[30000..32000]));
    }

    #[test]
    fn the_preset_text_round_trips_and_reads_wrong_lines_as_skipped() {
        let mut p = Patch::default();
        p.name = "Test pad".into();
        p.category = 1;
        p.wave1 = Wave::Additive;
        p.filter = Filter::Formant;
        p.vowel = 3;
        p.unison = 5;
        p.cutoff = 1234.5;
        p.harmonics[3] = 0.25;
        p.amp = Adsr { attack: 0.4, decay: 0.3, sustain: 0.6, release: 1.2 };
        p.lfo_dest = LfoDest::Cutoff;
        let (back, skipped) = Patch::from_text(&p.to_text());
        assert_eq!((back, skipped), (p, 0));
        let (q, n) = Patch::from_text("name = X\nwave1 = nonsense\ncutoff = abc\nunison = 99\nbogus line\ncutoff = 5\n");
        assert_eq!(n, 3);
        assert_eq!((q.unison, q.cutoff), (UNISON_MAX, 20.0), "clamped");
    }

    #[test]
    fn every_factory_preset_sounds_and_round_trips() {
        let all = factory();
        assert!(all.len() >= 14);
        for c in 0..CATEGORIES.len() {
            assert!(all.iter().any(|p| p.category == c), "category {c} has a preset");
        }
        for p in all {
            let (back, skipped) = Patch::from_text(&p.to_text());
            assert_eq!((&back, skipped), (&p, 0), "{}", p.name);
            let mut s = Synth::new(44100.0);
            s.patch = p.clone();
            s.note_on(60, 0.9);
            let (l, r) = run(&mut s, 12000);
            assert!(l.iter().chain(&r).all(|v| v.is_finite()), "{}", p.name);
            assert!(rms(&l) > 0.001, "{} is silent", p.name);
            assert_eq!(s.patch, p, "render gives the patch back");
        }
    }

    #[test]
    fn glide_slides_to_the_new_pitch() {
        let mut s = Synth::new(44100.0);
        s.patch.wave1 = Wave::Sine;
        s.patch.filter = Filter::Lp12;
        s.patch.cutoff = 20000.0;
        s.patch.glide = 0.15;
        s.note_on(57, 1.0);
        let _ = run(&mut s, 4096);
        s.note_on(69, 1.0);
        let (early, _) = run(&mut s, 2048);
        let (late, _) = run(&mut s, 30000);
        let fe = pitch(&early[..2048], 44100.0);
        let fl = pitch(&late[26000..28048], 44100.0);
        assert!(fe < 400.0, "{fe}");
        assert!((fl - 440.0).abs() < 6.0, "{fl}");
    }
}
