// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros Bass engine: one monophonic voice with three engines. `808` is a phase-locked sine / triangle with an
//! exponential pitch drop, a synthesized click and the 2nd and 3rd harmonics; `Bass` is two PolyBLEP oscillators with
//! unison, a clean sine sub and a zero-delay-feedback ladder (24 dB) or acid (18 dB) filter; `Log Drum` is two-operator
//! FM with a fast woody knock, a sub and a body resonance. After the engine comes a saturator that works on the part
//! above the sub crossover only, so the fundamental stays clean, and everything below the crossover is summed to mono.
//! Written for Eros Studio from the textbook forms; no allocation and no lock after `Bass::new`.
//! The patch's text form is the `.ebass` file (`Patch::to_text`).

use std::f32::consts::{PI, TAU};

pub use crate::synth::Adsr;
use crate::synth::{midi_hz, osc, Env, Stage, Wave, HARMONICS};

pub const UNISON_MAX: usize = 5;

macro_rules! choice {
    ($(#[$m:meta])* $ty:ident { $($v:ident => $s:expr),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $ty { $($v),+ }
        impl $ty {
            pub const ALL: &'static [$ty] = &[$($ty::$v),+];
            pub fn name(self) -> &'static str {
                match self { $($ty::$v => $s),+ }
            }
            pub fn of(name: &str) -> Option<$ty> {
                Self::ALL.iter().copied().find(|v| v.name() == name)
            }
        }
    };
}

choice!(
    /// The three engines.
    Mode { Eng808 => "808", Bass => "bass", LogDrum => "log_drum" }
);
choice!(
    /// The oscillator shapes of the bass engine.
    Shape { Saw => "saw", Square => "square", Triangle => "triangle", Sine => "sine" }
);
choice!(
    /// The bass engine's filters.
    Filter { Ladder24 => "ladder24", Acid303 => "acid303" }
);
choice!(
    /// The saturation flavours.
    Drive { Tube => "tube", Tape => "tape", Overdrive => "overdrive" }
);
choice!(
    /// When a new note slides from the old pitch.
    GlideMode { Legato => "legato", Always => "always" }
);
choice!(
    /// The shape of a slide.
    GlideCurve { Linear => "linear", Exponential => "exponential" }
);
choice!(
    /// The log drum's modulator against its carrier.
    Ratio { Two => "2:1", Three => "3:1", Four => "4:1" }
);

impl Shape {
    fn wave(self) -> Wave {
        match self {
            Shape::Saw => Wave::Saw,
            Shape::Square => Wave::Pulse,
            Shape::Triangle => Wave::Triangle,
            Shape::Sine => Wave::Sine,
        }
    }
}

impl Ratio {
    fn times(self) -> f32 {
        match self {
            Ratio::Two => 2.0,
            Ratio::Three => 3.0,
            Ratio::Four => 4.0,
        }
    }
}

/// The categories of an `.ebass` preset, as the browser files them.
pub const CATEGORIES: [&str; 7] = ["808", "Log Drum", "Sub Bass", "Reese & Wide Bass", "Analog / Moog Bass", "Acid / 303 Bass", "FM / Pluck Bass"];

/// Everything a sound is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    pub name: String,
    pub category: usize,
    pub mode: Mode,
    // Common.
    pub gain: f32,
    pub glide: f32,
    pub glide_mode: GlideMode,
    pub glide_curve: GlideCurve,
    /// The sub crossover, Hz: what is below is mono and is not saturated.
    pub crossover: f32,
    pub drive: f32,
    pub drive_type: Drive,
    pub amp: Adsr,
    /// The pitch drop (808 and log drum): semitones, and how long it takes to fall by 60 dB, seconds.
    pub pitch_amount: f32,
    pub pitch_decay: f32,
    pub pitch_curve: f32,
    // 808.
    /// 0 sine, 1 triangle.
    pub tone: f32,
    pub sub2: f32,
    pub sub3: f32,
    pub click: f32,
    pub click_tone: f32,
    // Bass.
    pub shape1: Shape,
    pub shape2: Shape,
    pub level2: f32,
    pub semi2: f32,
    pub detune2: f32,
    pub pulse_width: f32,
    pub unison: usize,
    pub unison_detune: f32,
    pub spread: f32,
    pub sub_level: f32,
    pub filter: Filter,
    pub cutoff: f32,
    pub resonance: f32,
    pub env_amount: f32,
    pub key_track: f32,
    pub fenv: Adsr,
    // Log drum.
    pub ratio: Ratio,
    pub knock: f32,
    pub knock_decay: f32,
    pub weight: f32,
    pub body: f32,
}

impl Default for Patch {
    fn default() -> Patch {
        Patch::named(String::new())
    }
}

impl Patch {
    pub fn named(name: String) -> Patch {
        Patch {
            name,
            category: 0,
            mode: Mode::Eng808,
            gain: 0.8,
            glide: 0.0,
            glide_mode: GlideMode::Legato,
            glide_curve: GlideCurve::Exponential,
            crossover: 120.0,
            drive: 0.0,
            drive_type: Drive::Tube,
            amp: Adsr { attack: 0.0, decay: 0.9, sustain: 0.0, release: 0.12 },
            pitch_amount: 12.0,
            pitch_decay: 0.06,
            pitch_curve: 0.5,
            tone: 0.0,
            sub2: 0.0,
            sub3: 0.0,
            click: 0.0,
            click_tone: 3000.0,
            shape1: Shape::Saw,
            shape2: Shape::Saw,
            level2: 0.0,
            semi2: 0.0,
            detune2: 8.0,
            pulse_width: 0.5,
            unison: 1,
            unison_detune: 12.0,
            spread: 0.5,
            sub_level: 0.0,
            filter: Filter::Ladder24,
            cutoff: 800.0,
            resonance: 0.2,
            env_amount: 2.0,
            key_track: 0.5,
            fenv: Adsr { attack: 0.0, decay: 0.3, sustain: 0.2, release: 0.2 },
            ratio: Ratio::Two,
            knock: 0.5,
            knock_decay: 0.04,
            weight: 0.6,
            body: 0.3,
        }
    }

    /// Every decimal setting by its `.ebass` key.
    fn floats(&mut self) -> Vec<(&'static str, &mut f32)> {
        vec![
            ("gain", &mut self.gain),
            ("glide", &mut self.glide),
            ("crossover", &mut self.crossover),
            ("drive", &mut self.drive),
            ("pitch_amount", &mut self.pitch_amount),
            ("pitch_decay", &mut self.pitch_decay),
            ("pitch_curve", &mut self.pitch_curve),
            ("tone", &mut self.tone),
            ("sub2", &mut self.sub2),
            ("sub3", &mut self.sub3),
            ("click", &mut self.click),
            ("click_tone", &mut self.click_tone),
            ("level2", &mut self.level2),
            ("semi2", &mut self.semi2),
            ("detune2", &mut self.detune2),
            ("pulse_width", &mut self.pulse_width),
            ("unison_detune", &mut self.unison_detune),
            ("spread", &mut self.spread),
            ("sub_level", &mut self.sub_level),
            ("cutoff", &mut self.cutoff),
            ("resonance", &mut self.resonance),
            ("env_amount", &mut self.env_amount),
            ("key_track", &mut self.key_track),
            ("knock", &mut self.knock),
            ("knock_decay", &mut self.knock_decay),
            ("weight", &mut self.weight),
            ("body", &mut self.body),
        ]
    }

    /// The `.ebass` text: `key = value` lines.
    pub fn to_text(&self) -> String {
        let mut s = String::from("# Eros Bass preset (.ebass)\nformat = 1\n");
        let mut kv = |k: &str, v: String| s.push_str(&format!("{k} = {v}\n"));
        kv("name", self.name.clone());
        kv("category", CATEGORIES[self.category.min(6)].into());
        kv("mode", self.mode.name().into());
        kv("shape1", self.shape1.name().into());
        kv("shape2", self.shape2.name().into());
        kv("filter", self.filter.name().into());
        kv("drive_type", self.drive_type.name().into());
        kv("glide_mode", self.glide_mode.name().into());
        kv("glide_curve", self.glide_curve.name().into());
        kv("ratio", self.ratio.name().into());
        kv("unison", self.unison.to_string());
        let mut me = self.clone();
        for (k, v) in me.floats() {
            kv(k, format!("{v}"));
        }
        for (p, a) in [("amp", self.amp), ("fenv", self.fenv)] {
            kv(p, format!("{} {} {} {}", a.attack, a.decay, a.sustain, a.release));
        }
        s
    }

    /// Reads `.ebass` text; what it does not say stays as in `Patch::default`, what it says wrongly is skipped.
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
                "mode" => Mode::of(v).map(|x| p.mode = x).is_some(),
                "shape1" => Shape::of(v).map(|x| p.shape1 = x).is_some(),
                "shape2" => Shape::of(v).map(|x| p.shape2 = x).is_some(),
                "filter" => Filter::of(v).map(|x| p.filter = x).is_some(),
                "drive_type" => Drive::of(v).map(|x| p.drive_type = x).is_some(),
                "glide_mode" => GlideMode::of(v).map(|x| p.glide_mode = x).is_some(),
                "glide_curve" => GlideCurve::of(v).map(|x| p.glide_curve = x).is_some(),
                "ratio" => Ratio::of(v).map(|x| p.ratio = x).is_some(),
                "unison" => v.trim().parse::<usize>().map(|n| p.unison = n.clamp(1, UNISON_MAX)).is_ok(),
                "amp" | "fenv" => {
                    let n: Vec<f32> = v.split_whitespace().filter_map(f).collect();
                    n.len() == 4 && {
                        let a = Adsr { attack: n[0].max(0.0), decay: n[1].max(0.0), sustain: n[2].clamp(0.0, 1.0), release: n[3].max(0.0) };
                        if k == "amp" { p.amp = a } else { p.fenv = a }
                        true
                    }
                }
                _ => match f(v) {
                    Some(x) => p.floats().into_iter().find(|(n, _)| *n == k).map(|(_, s)| *s = x).is_some(),
                    None => false,
                },
            };
            if !ok {
                skipped += 1;
            }
        }
        p.pulse_width = p.pulse_width.clamp(0.05, 0.95);
        p.cutoff = p.cutoff.clamp(20.0, 20000.0);
        p.crossover = p.crossover.clamp(80.0, 180.0);
        p.resonance = p.resonance.clamp(0.0, 1.0);
        (p, skipped)
    }
}

/// A zero-delay-feedback ladder of one-pole low-pass stages (3 for the acid filter, 4 for the ladder).
#[derive(Debug, Clone, Copy, Default)]
struct Ladder {
    s: [f32; 4],
}

impl Ladder {
    fn run(&mut self, x: f32, g: f32, k: f32, stages: usize) -> f32 {
        let big = g / (1.0 + g);
        let inv = 1.0 / (1.0 + g);
        let (sigma, g_n) = if stages == 4 {
            ((big * big * big * self.s[0] + big * big * self.s[1] + big * self.s[2] + self.s[3]) * inv, big.powi(4))
        } else {
            ((big * big * self.s[0] + big * self.s[1] + self.s[2]) * inv, big.powi(3))
        };
        let mut u = ((x - k * sigma) / (1.0 + k * g_n)).tanh();
        for s in self.s.iter_mut().take(stages) {
            let v = (u - *s) * big;
            let y = v + *s;
            *s = y + v;
            u = y;
        }
        u
    }
}

/// A second-order Butterworth state variable filter (trapezoidal form); two in a row make a Linkwitz-Riley crossover.
#[derive(Debug, Clone, Copy, Default)]
struct Svf2 {
    s1: f32,
    s2: f32,
}

impl Svf2 {
    /// (low-pass, high-pass) of `x` at the tangent warp `g`.
    fn run(&mut self, x: f32, g: f32) -> (f32, f32) {
        const K: f32 = std::f32::consts::SQRT_2;
        let a1 = 1.0 / (1.0 + g * (g + K));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = x - self.s2;
        let v1 = a1 * self.s1 + a2 * v3;
        let v2 = self.s2 + a2 * self.s1 + a3 * v3;
        self.s1 = 2.0 * v1 - self.s1;
        self.s2 = 2.0 * v2 - self.s2;
        (v2, x - K * v1 - v2)
    }
}

/// A fourth-order Linkwitz-Riley split: the low band and the high band, which add back to the input.
#[derive(Debug, Clone, Copy, Default)]
struct Split {
    a: Svf2,
    b: Svf2,
}

impl Split {
    fn low(&mut self, x: f32, g: f32) -> f32 {
        let (l1, _) = self.a.run(x, g);
        self.b.run(l1, g).0
    }

    fn high(&mut self, x: f32, g: f32) -> f32 {
        let (_, h1) = self.a.run(x, g);
        self.b.run(h1, g).1
    }
}

/// A band-pass resonator (the trapezoidal state variable filter's band output).
#[derive(Debug, Clone, Copy, Default)]
struct Reso {
    s1: f32,
    s2: f32,
}

impl Reso {
    fn run(&mut self, x: f32, g: f32, k: f32) -> f32 {
        let a1 = 1.0 / (1.0 + g * (g + k));
        let v1 = a1 * (self.s1 + g * (x - self.s2));
        let v2 = self.s2 + g * v1;
        self.s1 = 2.0 * v1 - self.s1;
        self.s2 = 2.0 * v2 - self.s2;
        v1
    }
}

fn shape_of(kind: Drive, u: f32) -> f32 {
    match kind {
        Drive::Tube => (u + 0.25).tanh() - 0.25f32.tanh(),
        Drive::Tape => {
            let c = u.clamp(-1.0, 1.0);
            1.5 * (c - c * c * c / 3.0)
        }
        Drive::Overdrive => u / (1.0 + u.powi(4)).powf(0.25),
    }
}

const NO_HARMONICS: [f32; HARMONICS] = [0.0; HARMONICS];

/// The held notes, newest last.
const HELD: usize = 16;

/// The bass voice.
pub struct Bass {
    rate: f32,
    pub patch: Patch,
    held: [u8; HELD],
    n_held: usize,
    vel: f32,
    /// The pitch now and where it goes, in semitones (MIDI note numbers).
    semi: f32,
    target: f32,
    step: f32,
    amp: Env,
    fenv: Env,
    pitch_env: f32,
    click_env: f32,
    knock_env: f32,
    phase: f32,
    phase2: f32,
    mod_phase: f32,
    uni: [f32; UNISON_MAX],
    sub: f32,
    ladder: [Ladder; 2],
    click_lp: f32,
    noise: u32,
    cross: Split,
    split: [Split; 2],
    body: Reso,
}

impl Bass {
    pub fn new(rate: f32) -> Bass {
        Bass {
            rate: rate.max(8000.0),
            patch: Patch::default(),
            held: [0; HELD],
            n_held: 0,
            vel: 1.0,
            semi: 33.0,
            target: 33.0,
            step: 0.0,
            amp: Env::OFF,
            fenv: Env::OFF,
            pitch_env: 0.0,
            click_env: 0.0,
            knock_env: 0.0,
            phase: 0.0,
            phase2: 0.0,
            mod_phase: 0.0,
            uni: [0.0; UNISON_MAX],
            sub: 0.0,
            ladder: [Ladder::default(); 2],
            click_lp: 0.0,
            noise: 0x1234_5678,
            cross: Split::default(),
            split: [Split::default(); 2],
            body: Reso::default(),
        }
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.max(8000.0);
    }

    /// Whether the voice still sounds (a note is held or its tail has not died).
    pub fn active(&self) -> bool {
        self.amp.stage != Stage::Idle
    }

    pub fn all_off(&mut self) {
        self.n_held = 0;
        self.amp = Env::OFF;
        self.fenv = Env::OFF;
        self.ladder = [Ladder::default(); 2];
        self.cross = Split::default();
        self.split = [Split::default(); 2];
        self.body = Reso::default();
    }

    fn white(&mut self) -> f32 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        self.noise as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// The semitones per sample a slide of `from` to `to` takes (linear slides).
    fn slide_step(&self, from: f32, to: f32) -> f32 {
        let samples = (self.patch.glide * self.rate).max(1.0);
        (to - from) / samples
    }

    pub fn note_on(&mut self, key: u8, vel: f32) {
        let sounding = self.active();
        let overlap = sounding && self.n_held > 0;
        if self.n_held == HELD {
            self.held.copy_within(1.., 0);
            self.n_held -= 1;
        }
        self.held[self.n_held] = key;
        self.n_held += 1;
        self.vel = 0.25 + 0.75 * vel.clamp(0.0, 1.0);
        let to = f32::from(key);
        let glides = self.patch.glide > 0.0 && (self.patch.glide_mode == GlideMode::Always || overlap) && (sounding || self.patch.glide_mode == GlideMode::Always);
        if glides {
            self.step = self.slide_step(self.semi, to);
        } else {
            self.semi = to;
            self.step = 0.0;
        }
        self.target = to;
        // A legato note under a held one slides without a new attack.
        if self.patch.glide_mode == GlideMode::Legato && overlap {
            return;
        }
        let fresh = self.amp.v < 0.05;
        self.amp.stage = Stage::Attack;
        self.fenv.stage = Stage::Attack;
        if fresh {
            self.amp.v = 0.0;
            self.fenv.v = 0.0;
        }
        self.pitch_env = 1.0;
        self.click_env = 1.0;
        self.knock_env = 1.0;
        if fresh || self.patch.mode == Mode::Eng808 && self.amp.v < 0.05 {
            self.phase = 0.0;
            self.mod_phase = 0.0;
            self.sub = 0.0;
        }
    }

    pub fn note_off(&mut self, key: u8) {
        if let Some(i) = self.held[..self.n_held].iter().rposition(|k| *k == key) {
            self.held.copy_within(i + 1..self.n_held, i);
            self.n_held -= 1;
        }
        if self.n_held > 0 {
            // Back to the note still held: a slide, with no new attack.
            let to = f32::from(self.held[self.n_held - 1]);
            self.step = if self.patch.glide > 0.0 { self.slide_step(self.semi, to) } else { 0.0 };
            if self.patch.glide <= 0.0 {
                self.semi = to;
            }
            self.target = to;
        } else {
            self.amp.stage = Stage::Release;
            self.fenv.stage = Stage::Release;
        }
    }

    /// Adds `l.len()` frames of sound to `l` and `r`.
    pub fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        let p = std::mem::replace(&mut self.patch, Patch::named(String::new()));
        let rate = self.rate;
        let inv_rate = 1.0 / rate;
        let cross_g = (PI * p.crossover.clamp(80.0, 180.0) / rate).tan();
        // The curve bends the fall without changing how long it lasts: the shaped value falls 60 dB in `pitch_decay`.
        let pitch_exp = 1.0 + p.pitch_curve * 3.0;
        let pitch_fall = if p.pitch_decay <= 0.0 { 0.0 } else { (-6.9 / (p.pitch_decay * rate * pitch_exp)).exp() };
        let knock_fall = if p.knock_decay <= 0.0 { 0.0 } else { (-6.9 / (p.knock_decay * rate)).exp() };
        let click_fall = (-6.9 / (0.006 * rate)).exp();
        let click_k = 1.0 - (-TAU * p.click_tone.clamp(200.0, 12000.0) / rate).exp();
        let exp_glide = 1.0 - (-1.0 / (p.glide.max(0.001) * rate * 0.25)).exp();
        let uni = p.unison.clamp(1, UNISON_MAX);
        let drive_pre = 1.0 + 14.0 * p.drive;
        let drive_norm = 1.0 / shape_of(p.drive_type, drive_pre).abs().max(0.05);
        let drive_mix = (p.drive * 2.0).min(1.0);
        for i in 0..n {
            // The slide.
            if (self.target - self.semi).abs() > 1e-4 {
                match p.glide_curve {
                    GlideCurve::Exponential if p.glide > 0.0 => self.semi += (self.target - self.semi) * exp_glide,
                    _ => {
                        self.semi += self.step;
                        if (self.step > 0.0 && self.semi > self.target) || (self.step < 0.0 && self.semi < self.target) || self.step == 0.0 {
                            self.semi = self.target;
                        }
                    }
                }
            }
            let amp = self.amp.step(&p.amp, rate);
            let fenv = self.fenv.step(&p.fenv, rate);
            self.pitch_env *= pitch_fall;
            self.click_env *= click_fall;
            self.knock_env *= knock_fall;
            if self.amp.stage == Stage::Idle {
                // The tail is over: nothing to make, but the crossover and filters keep running on silence.
                continue;
            }
            let drop = self.pitch_env.powf(pitch_exp);
            let (mut yl, mut yr);
            match p.mode {
                Mode::Eng808 => {
                    let hz = midi_hz(self.semi + p.pitch_amount * drop);
                    self.phase = (self.phase + hz * inv_rate).fract();
                    let ph = self.phase;
                    let sine = (ph * TAU).sin();
                    let tri = 4.0 * (ph - 0.5).abs() - 1.0;
                    let mut y = sine * (1.0 - p.tone) + tri * p.tone;
                    y += p.sub2 * (2.0 * ph * TAU).sin() + p.sub3 * (3.0 * ph * TAU).sin();
                    y *= 1.0 / (1.0 + p.sub2 + p.sub3).sqrt();
                    if p.click > 0.0 {
                        let w = self.white();
                        self.click_lp += click_k * (w - self.click_lp);
                        y += p.click * self.click_env * (self.click_lp * 2.0 + (ph * 30.0 * TAU).sin() * 0.3);
                    }
                    (yl, yr) = (y, y);
                }
                Mode::Bass => {
                    let base = self.semi;
                    let hz = midi_hz(base);
                    let dt = hz * inv_rate;
                    let w1 = p.shape1.wave();
                    let w2 = p.shape2.wave();
                    let (mut sl, mut sr) = (0.0, 0.0);
                    for u in 0..uni {
                        let pos = if uni > 1 { u as f32 / (uni - 1) as f32 * 2.0 - 1.0 } else { 0.0 };
                        let f = ((pos * p.unison_detune) / 1200.0).exp2();
                        self.uni[u] = (self.uni[u] + dt * f).fract();
                        let v = osc(w1, self.uni[u], dt * f, p.pulse_width, &NO_HARMONICS);
                        let pan = (pos * p.spread * 0.5 + 0.5) * PI * 0.5;
                        sl += v * pan.cos();
                        sr += v * pan.sin();
                    }
                    let un = 1.0 / (uni as f32).sqrt();
                    sl *= un;
                    sr *= un;
                    if p.level2 > 0.0 {
                        let f2 = ((p.semi2 * 100.0 + p.detune2) / 1200.0).exp2();
                        self.phase2 = (self.phase2 + dt * f2).fract();
                        let v = osc(w2, self.phase2, dt * f2, p.pulse_width, &NO_HARMONICS) * p.level2;
                        sl += v;
                        sr += v;
                    }
                    // The filter: the cutoff follows the key and the envelope.
                    let oct = p.env_amount * fenv + p.key_track * (base - 60.0) / 12.0;
                    let fc = (p.cutoff * oct.exp2()).clamp(20.0, 0.45 * rate);
                    let g = (PI * fc / rate).tan();
                    let (stages, kmax) = if p.filter == Filter::Acid303 { (3, 7.5) } else { (4, 3.95) };
                    let k = p.resonance.clamp(0.0, 1.0) * kmax;
                    let comp = 1.0 + 0.5 * p.resonance;
                    yl = self.ladder[0].run(sl * comp, g, k, stages);
                    yr = self.ladder[1].run(sr * comp, g, k, stages);
                    // The sub: a clean sine an octave down, after the filter, in the middle.
                    if p.sub_level > 0.0 {
                        self.sub = (self.sub + hz * 0.5 * inv_rate).fract();
                        let s = (self.sub * TAU).sin() * p.sub_level;
                        yl += s;
                        yr += s;
                    }
                }
                Mode::LogDrum => {
                    let hz = midi_hz(self.semi + p.pitch_amount * drop);
                    self.phase = (self.phase + hz * inv_rate).fract();
                    self.mod_phase = (self.mod_phase + hz * p.ratio.times() * inv_rate).fract();
                    let index = p.knock * 6.0 * self.knock_env;
                    let fm = (self.phase * TAU + index * (self.mod_phase * TAU).sin()).sin();
                    let sub = (self.phase * TAU).sin() * p.weight;
                    let mut y = fm * 0.7 + sub;
                    if p.body > 0.0 {
                        let g = (PI * hz.clamp(20.0, 0.45 * rate) / rate).tan();
                        let q = 2.0 + 30.0 * p.body;
                        let res = self.body.run(y, g, 1.0 / q);
                        y += res * p.body * 2.0;
                    }
                    (yl, yr) = (y, y);
                }
            }
            // The saturator works on what is above the crossover; what is below is the clean, mono sub.
            let low = self.cross.low((yl + yr) * 0.5, cross_g);
            let mut out = [yl, yr];
            for (c, x) in out.iter_mut().enumerate() {
                let d = if drive_mix > 0.0 { *x + (shape_of(p.drive_type, *x * drive_pre) * drive_norm - *x) * drive_mix } else { *x };
                *x = low + self.split[c].high(d, cross_g);
            }
            let a = amp * self.vel * p.gain;
            // The last stage: a soft clip.
            let clip = |x: f32| x / (1.0 + x * x * 0.3).sqrt().max(1.0);
            l[i] += clip(out[0] * a);
            r[i] += clip(out[1] * a);
        }
        self.patch = p;
    }
}

/// The presets Eros Bass ships with, one or more for each category.
pub fn factory() -> Vec<Patch> {
    let mut v = Vec::new();
    let mut add = |name: &str, category: usize, f: &dyn Fn(&mut Patch)| {
        let mut p = Patch::named(name.to_string());
        p.category = category;
        f(&mut p);
        v.push(p);
    };
    let adsr = |a: f32, d: f32, s: f32, r: f32| Adsr { attack: a, decay: d, sustain: s, release: r };
    add("808 Classic", 0, &|p| {
        p.amp = adsr(0.0, 1.1, 0.0, 0.15);
        p.pitch_amount = 12.0;
        p.pitch_decay = 0.05;
        p.click = 0.2;
    });
    add("808 Boom", 0, &|p| {
        p.amp = adsr(0.0, 2.2, 0.0, 0.3);
        p.pitch_amount = 24.0;
        p.pitch_decay = 0.09;
        p.pitch_curve = 0.7;
        p.sub2 = 0.12;
        p.drive = 0.25;
    });
    add("808 Distorted", 0, &|p| {
        p.amp = adsr(0.0, 1.4, 0.0, 0.2);
        p.pitch_amount = 14.0;
        p.sub2 = 0.3;
        p.sub3 = 0.15;
        p.drive = 0.7;
        p.drive_type = Drive::Overdrive;
        p.click = 0.35;
    });
    add("808 Soft Tri", 0, &|p| {
        p.amp = adsr(0.002, 0.9, 0.1, 0.2);
        p.tone = 0.7;
        p.pitch_amount = 7.0;
        p.pitch_decay = 0.03;
        p.drive = 0.3;
        p.drive_type = Drive::Tape;
    });
    add("Log Amapiano", 1, &|p| {
        p.mode = Mode::LogDrum;
        p.amp = adsr(0.0, 0.55, 0.0, 0.1);
        p.pitch_amount = 5.0;
        p.pitch_decay = 0.05;
        p.knock = 0.6;
        p.knock_decay = 0.05;
        p.body = 0.5;
        p.drive = 0.2;
    });
    add("Log Deep", 1, &|p| {
        p.mode = Mode::LogDrum;
        p.ratio = Ratio::Three;
        p.amp = adsr(0.0, 0.9, 0.0, 0.15);
        p.pitch_amount = 3.0;
        p.knock = 0.4;
        p.weight = 0.9;
        p.body = 0.25;
    });
    add("Pure Sub", 2, &|p| {
        p.mode = Mode::Bass;
        p.shape1 = Shape::Sine;
        p.amp = adsr(0.004, 0.3, 0.9, 0.12);
        p.cutoff = 4000.0;
        p.resonance = 0.0;
        p.env_amount = 0.0;
        p.key_track = 0.0;
    });
    add("Sub Triangle", 2, &|p| {
        p.mode = Mode::Bass;
        p.shape1 = Shape::Triangle;
        p.sub_level = 0.6;
        p.amp = adsr(0.005, 0.3, 0.85, 0.15);
        p.cutoff = 900.0;
        p.env_amount = 0.5;
    });
    add("Reese Wide", 3, &|p| {
        p.mode = Mode::Bass;
        p.shape1 = Shape::Saw;
        p.shape2 = Shape::Saw;
        p.level2 = 0.9;
        p.detune2 = 14.0;
        p.unison = 3;
        p.unison_detune = 18.0;
        p.spread = 0.9;
        p.sub_level = 0.5;
        p.cutoff = 500.0;
        p.resonance = 0.25;
        p.env_amount = 1.0;
        p.amp = adsr(0.01, 0.4, 0.9, 0.25);
        p.drive = 0.3;
    });
    add("Neuro Growl", 3, &|p| {
        p.mode = Mode::Bass;
        p.shape1 = Shape::Square;
        p.shape2 = Shape::Saw;
        p.level2 = 0.7;
        p.unison = 5;
        p.unison_detune = 24.0;
        p.cutoff = 350.0;
        p.resonance = 0.55;
        p.env_amount = 3.0;
        p.fenv = adsr(0.0, 0.25, 0.1, 0.2);
        p.drive = 0.6;
        p.drive_type = Drive::Overdrive;
    });
    add("Moog Low", 4, &|p| {
        p.mode = Mode::Bass;
        p.shape1 = Shape::Saw;
        p.shape2 = Shape::Square;
        p.level2 = 0.6;
        p.semi2 = -12.0;
        p.detune2 = 4.0;
        p.cutoff = 300.0;
        p.resonance = 0.35;
        p.env_amount = 2.5;
        p.fenv = adsr(0.0, 0.2, 0.25, 0.2);
        p.amp = adsr(0.002, 0.3, 0.8, 0.12);
    });
    add("Fat Square", 4, &|p| {
        p.mode = Mode::Bass;
        p.shape1 = Shape::Square;
        p.pulse_width = 0.4;
        p.sub_level = 0.4;
        p.cutoff = 600.0;
        p.resonance = 0.3;
        p.env_amount = 1.5;
        p.glide = 0.08;
    });
    add("Acid 303", 5, &|p| {
        p.mode = Mode::Bass;
        p.filter = Filter::Acid303;
        p.shape1 = Shape::Saw;
        p.cutoff = 260.0;
        p.resonance = 0.8;
        p.env_amount = 3.5;
        p.fenv = adsr(0.0, 0.18, 0.0, 0.1);
        p.amp = adsr(0.002, 0.25, 0.6, 0.06);
        p.glide = 0.06;
        p.glide_mode = GlideMode::Legato;
        p.glide_curve = GlideCurve::Linear;
    });
    add("Acid Squelch", 5, &|p| {
        p.mode = Mode::Bass;
        p.filter = Filter::Acid303;
        p.shape1 = Shape::Square;
        p.cutoff = 200.0;
        p.resonance = 0.9;
        p.env_amount = 4.0;
        p.fenv = adsr(0.0, 0.12, 0.0, 0.08);
        p.drive = 0.3;
    });
    add("FM Pluck Bass", 6, &|p| {
        p.mode = Mode::LogDrum;
        p.ratio = Ratio::Four;
        p.amp = adsr(0.0, 0.35, 0.0, 0.1);
        p.pitch_amount = 0.0;
        p.knock = 0.9;
        p.knock_decay = 0.12;
        p.weight = 0.3;
        p.body = 0.1;
    });
    add("Pluck Bass", 6, &|p| {
        p.mode = Mode::Bass;
        p.shape1 = Shape::Saw;
        p.cutoff = 250.0;
        p.resonance = 0.3;
        p.env_amount = 3.0;
        p.fenv = adsr(0.0, 0.14, 0.0, 0.1);
        p.amp = adsr(0.0, 0.4, 0.0, 0.1);
        p.sub_level = 0.5;
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;

    fn run(b: &mut Bass, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        for (cl, cr) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
            b.render(cl, cr);
        }
        (l, r)
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// Rising zero crossings per second.
    fn hz(x: &[f32]) -> f32 {
        let n = x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        n as f32 * RATE / x.len() as f32
    }

    fn with(p: Patch) -> Bass {
        let mut b = Bass::new(RATE);
        b.patch = p;
        b
    }

    #[test]
    fn the_808_drops_in_pitch_and_settles_on_the_note() {
        let mut p = Patch::default();
        p.pitch_amount = 24.0;
        p.pitch_decay = 0.08;
        p.amp = Adsr { attack: 0.0, decay: 4.0, sustain: 1.0, release: 0.1 };
        let mut b = with(p);
        b.note_on(33, 1.0); // A1, 55 Hz
        let (l, _) = run(&mut b, 48000);
        let early = hz(&l[..960]);
        let late = hz(&l[24000..48000]);
        assert!(early > late * 1.5, "the start is higher: {early} vs {late}");
        assert!((late - 55.0).abs() < 3.0, "it settles on the note: {late}");
    }

    #[test]
    fn the_crossover_keeps_the_sub_in_the_middle_and_the_top_wide() {
        // The sub alone: the two channels are the same.
        let mut p = Patch::default();
        p.mode = Mode::Bass;
        p.shape1 = Shape::Sine;
        p.sub_level = 1.0;
        p.amp = Adsr { attack: 0.0, decay: 1.0, sustain: 1.0, release: 0.1 };
        let mut b = with(p);
        b.note_on(36, 1.0);
        let (l, r) = run(&mut b, 24000);
        let side: Vec<f32> = l.iter().zip(&r).map(|(a, b)| a - b).collect();
        assert!(rms(&side) < 1e-4, "{}", rms(&side));
        assert!(rms(&l) > 0.05);
        // A wide patch: the highs differ between the channels, the lows hardly.
        let mut w = Patch::default();
        w.mode = Mode::Bass;
        w.unison = 5;
        w.unison_detune = 30.0;
        w.spread = 1.0;
        w.cutoff = 8000.0;
        w.env_amount = 0.0;
        w.key_track = 0.0;
        w.amp = Adsr { attack: 0.0, decay: 1.0, sustain: 1.0, release: 0.1 };
        let mut b = with(w);
        b.note_on(28, 1.0);
        let (l, r) = run(&mut b, 24000);
        let side: Vec<f32> = l.iter().zip(&r).map(|(a, b)| a - b).collect();
        assert!(rms(&side) > 0.02, "wide: {}", rms(&side));
        // Under the crossover the two channels agree far more than over the whole range.
        let low = |x: &[f32]| {
            let (mut a, mut b) = (0.0, 0.0);
            x.iter().map(|v| { a += 0.012 * (v - a); b += 0.012 * (a - b); b }).collect::<Vec<f32>>()
        };
        let mid: Vec<f32> = l.iter().zip(&r).map(|(a, b)| a + b).collect();
        let (full, under) = (rms(&side) / rms(&mid), rms(&low(&side)) / rms(&low(&mid)));
        assert!(under < full * 0.5, "side over mid: {under} under the crossover, {full} overall");
    }

    #[test]
    fn the_saturator_adds_harmonics_and_leaves_the_fundamental() {
        let note = |drive: f32| {
            let mut p = Patch::default();
            p.drive = drive;
            p.amp = Adsr { attack: 0.0, decay: 4.0, sustain: 1.0, release: 0.1 };
            p.pitch_amount = 0.0;
            let mut b = with(p);
            b.note_on(33, 1.0);
            run(&mut b, 24000).0
        };
        let clean = note(0.0);
        let hot = note(0.9);
        let hi = |x: &[f32]| {
            // What is left after taking out the sub with a one-pole low-pass.
            let mut lp = 0.0;
            let hp: Vec<f32> = x.iter().map(|v| { lp += 0.15 * (v - lp); v - lp }).collect();
            rms(&hp[4800..])
        };
        assert!(hi(&hot) > hi(&clean) * 3.0, "harmonics: {} vs {}", hi(&hot), hi(&clean));
        // The fundamental (55 Hz, 22 whole cycles in the window) keeps its size.
        let fund = |x: &[f32]| {
            let w = &x[4800..];
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for (i, v) in w.iter().enumerate() {
                let a = TAU * 55.0 * i as f32 / RATE;
                re += v * a.cos();
                im += v * a.sin();
            }
            (re * re + im * im).sqrt() / w.len() as f32
        };
        assert!((fund(&hot) / fund(&clean) - 1.0).abs() < 0.15, "fundamental {} vs {}", fund(&hot), fund(&clean));
    }

    #[test]
    fn the_log_drum_knocks_then_rings_low() {
        let mut p = Patch::default();
        p.mode = Mode::LogDrum;
        p.knock = 1.0;
        p.knock_decay = 0.03;
        p.amp = Adsr { attack: 0.0, decay: 3.0, sustain: 1.0, release: 0.1 };
        let mut b = with(p);
        b.note_on(45, 1.0);
        let (l, _) = run(&mut b, 24000);
        assert!(hz(&l[..960]) > hz(&l[12000..24000]) * 1.3, "bright at the start: {} vs {}", hz(&l[..960]), hz(&l[12000..]));
        assert!(rms(&l[12000..]) > 0.02, "the body rings");
    }

    #[test]
    fn legato_slides_between_held_notes_and_a_released_note_does_not() {
        let mut p = Patch::default();
        p.mode = Mode::Bass;
        p.shape1 = Shape::Sine;
        p.cutoff = 8000.0;
        p.glide = 0.2;
        p.glide_curve = GlideCurve::Linear;
        p.glide_mode = GlideMode::Legato;
        p.amp = Adsr { attack: 0.0, decay: 4.0, sustain: 1.0, release: 0.05 };
        let mut b = with(p.clone());
        b.note_on(36, 1.0);
        run(&mut b, 4800);
        b.note_on(48, 1.0);
        let (l, _) = run(&mut b, 4800);
        assert!(hz(&l[..1200]) < 100.0, "still sliding: {}", hz(&l[..1200]));
        let (l, _) = run(&mut b, 24000);
        assert!((hz(&l[12000..]) - 130.8).abs() < 6.0, "arrived: {}", hz(&l[12000..]));
        // Always: the first note after silence also starts from the last pitch.
        p.glide_mode = GlideMode::Always;
        let mut b = with(p);
        b.note_on(36, 1.0);
        run(&mut b, 4800);
        b.note_off(36);
        run(&mut b, 24000);
        b.note_on(48, 1.0);
        let (l, _) = run(&mut b, 2400);
        assert!(hz(&l[..1200]) < 100.0, "always glides: {}", hz(&l[..1200]));
    }

    #[test]
    fn every_engine_and_filter_makes_finite_sound_even_at_the_extremes() {
        for mode in Mode::ALL {
            for filter in Filter::ALL {
                for drive in Drive::ALL {
                    let mut p = Patch::default();
                    p.mode = *mode;
                    p.filter = *filter;
                    p.drive_type = *drive;
                    p.resonance = 1.0;
                    p.cutoff = 20000.0;
                    p.env_amount = 6.0;
                    p.drive = 1.0;
                    p.knock = 1.0;
                    p.body = 1.0;
                    p.click = 1.0;
                    p.level2 = 1.0;
                    p.unison = 5;
                    p.amp = Adsr { attack: 0.0, decay: 1.0, sustain: 1.0, release: 0.1 };
                    let mut b = with(p);
                    b.note_on(24, 1.0);
                    b.note_on(100, 1.0);
                    let (l, r) = run(&mut b, 12000);
                    assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 3.0), "{mode:?} {filter:?} {drive:?}");
                    assert!(rms(&l) > 1e-4, "{mode:?} {filter:?} {drive:?} sounds");
                }
            }
        }
    }

    #[test]
    fn the_voice_dies_after_the_release() {
        let mut b = with(Patch::default());
        b.note_on(40, 1.0);
        run(&mut b, 4800);
        b.note_off(40);
        run(&mut b, 48000);
        assert!(!b.active());
        let (l, _) = run(&mut b, 1024);
        assert!(l.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn the_preset_text_round_trips_and_reads_wrong_lines_as_skipped() {
        for p in factory() {
            let (q, skipped) = Patch::from_text(&p.to_text());
            assert_eq!(skipped, 0, "{}", p.name);
            assert_eq!(q, p, "{}", p.name);
        }
        let (p, skipped) = Patch::from_text("format = 1\nmode = bass\ncutoff = loud\nnonsense\nglide = 0.3\n");
        assert_eq!((p.mode, p.glide, skipped), (Mode::Bass, 0.3, 2));
    }

    #[test]
    fn every_factory_preset_sounds_and_every_category_has_one() {
        let all = factory();
        for c in 0..7 {
            assert!(all.iter().any(|p| p.category == c), "category {c}");
        }
        for p in all {
            let name = p.name.clone();
            let mut b = with(p);
            b.note_on(36, 0.9);
            let (l, r) = run(&mut b, 24000);
            assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 2.0), "{name}");
            assert!(rms(&l[..9600]) > 0.01, "{name} sounds: {}", rms(&l[..9600]));
        }
    }
}
