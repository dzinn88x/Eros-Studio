// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros Drum engine: drum sounds made from maths, no samples. A sound (`Patch`, saved as `.edrum`) is a category and 18
//! numbers; the category picks the engine (kick / 808, snare, clap, hi-hat / cymbal, tom / percussion). Sixteen pads each hold
//! one sound (`DrumKit`, saved as `.edrumkit`), play on keys 36 + n, and go to eight stereo outputs. `analyze` turns a
//! recording into a patch (category guessed from its length, pitch and spectrum), so a sample becomes a sound whose knobs
//! can be edited.

use std::f32::consts::TAU;

use crate::analysis::fft;
use crate::synth::Svf;

pub const PADS: usize = 16;
pub const OUTS: usize = 8;
/// Pad n plays on key `BASE_NOTE + n`.
pub const BASE_NOTE: u8 = 36;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Kick,
    Bass808,
    Snare,
    Clap,
    HiHat,
    OpenHat,
    Cymbal,
    Tom,
    Perc,
    Fx,
}

names!(Category,
    Category::Kick => "Kick", Category::Bass808 => "808", Category::Snare => "Snare", Category::Clap => "Clap", Category::HiHat => "Hi-Hat",
    Category::OpenHat => "Open Hat", Category::Cymbal => "Cymbal", Category::Tom => "Tom", Category::Perc => "Perc", Category::Fx => "FX");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    Kick,
    Snare,
    Clap,
    Hat,
    Tom,
}

impl Category {
    fn engine(self) -> Engine {
        match self {
            Category::Kick | Category::Bass808 => Engine::Kick,
            Category::Snare => Engine::Snare,
            Category::Clap => Engine::Clap,
            Category::HiHat | Category::OpenHat | Category::Cymbal => Engine::Hat,
            Category::Tom | Category::Perc | Category::Fx => Engine::Tom,
        }
    }
}

/// A sound's numbers.
pub struct Info {
    pub key: &'static str,
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
}

pub const NP: usize = 18;
pub const TUNE: usize = 0;
pub const SWEEP: usize = 1;
pub const SWEEP_T: usize = 2;
pub const DECAY: usize = 3;
pub const TONE: usize = 4;
pub const CLICK: usize = 5;
pub const DRIVE: usize = 6;
pub const NOISE: usize = 7;
pub const CUT: usize = 8;
pub const RESO: usize = 9;
pub const BODY2: usize = 10;
pub const BURSTS: usize = 11;
pub const SPREAD: usize = 12;
pub const FM: usize = 13;
pub const METAL: usize = 14;
pub const GLIDE: usize = 15;
pub const VOL: usize = 16;
pub const PAN: usize = 17;

pub const INFO: [Info; NP] = [
    Info { key: "tune", label: "Tune", min: 20.0, max: 2000.0 },
    Info { key: "sweep", label: "Sweep", min: -48.0, max: 48.0 },
    Info { key: "sweep_time", label: "Sweep time", min: 0.005, max: 0.5 },
    Info { key: "decay", label: "Decay", min: 0.02, max: 4.0 },
    Info { key: "tone", label: "Tone", min: 0.0, max: 1.0 },
    Info { key: "click", label: "Click", min: 0.0, max: 1.0 },
    Info { key: "drive", label: "Drive", min: 0.0, max: 1.0 },
    Info { key: "noise", label: "Noise", min: 0.0, max: 1.0 },
    Info { key: "cutoff", label: "Cutoff", min: 100.0, max: 16000.0 },
    Info { key: "reso", label: "Reso", min: 0.0, max: 1.0 },
    Info { key: "body2", label: "Body 2", min: 1.0, max: 3.0 },
    Info { key: "bursts", label: "Bursts", min: 1.0, max: 6.0 },
    Info { key: "spread", label: "Spread", min: 0.004, max: 0.03 },
    Info { key: "fm", label: "FM", min: 0.0, max: 1.0 },
    Info { key: "metal", label: "Metal", min: 0.5, max: 1.5 },
    Info { key: "glide", label: "Glide", min: 0.0, max: 0.5 },
    Info { key: "volume", label: "Volume", min: 0.0, max: 1.5 },
    Info { key: "pan", label: "Pan", min: -1.0, max: 1.0 },
];

/// One drum sound (`.edrum`).
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    pub name: String,
    pub category: Category,
    /// The sound can be played at other pitches (keys above the pads, and glide): for 808s and toms.
    pub melodic: bool,
    /// Playing the pad cuts the other pads of the same group (0: none), as a closed hat cuts an open one.
    pub choke: u8,
    /// The output (0: main).
    pub out: u8,
    pub v: [f32; NP],
}

impl Default for Patch {
    fn default() -> Patch {
        Patch::new(Category::Kick)
    }
}

impl Patch {
    /// A sound of the category with its usual settings.
    pub fn new(category: Category) -> Patch {
        //          tune   sweep sw_t  decay tone  click drive noise cut    reso body2 bursts spread fm   metal glide vol  pan
        let v: [f32; NP] = match category {
            Category::Kick => [52.0, 30.0, 0.04, 0.45, 0.2, 0.3, 0.2, 0.0, 3000.0, 0.2, 1.5, 1.0, 0.01, 0.0, 1.0, 0.0, 0.9, 0.0],
            Category::Bass808 => [45.0, 12.0, 0.03, 1.6, 0.1, 0.15, 0.35, 0.0, 3000.0, 0.2, 1.5, 1.0, 0.01, 0.0, 1.0, 0.05, 0.9, 0.0],
            Category::Snare => [190.0, 4.0, 0.02, 0.22, 0.5, 0.4, 0.15, 0.65, 2200.0, 0.3, 1.5, 1.0, 0.01, 0.0, 1.0, 0.0, 0.85, 0.0],
            Category::Clap => [190.0, 0.0, 0.02, 0.35, 0.5, 0.0, 0.1, 1.0, 1400.0, 0.35, 1.5, 4.0, 0.011, 0.0, 1.0, 0.0, 0.85, 0.0],
            Category::HiHat => [205.0, 0.0, 0.02, 0.06, 0.5, 0.0, 0.0, 0.1, 7500.0, 0.1, 1.5, 1.0, 0.01, 0.4, 1.0, 0.0, 0.7, 0.0],
            Category::OpenHat => [205.0, 0.0, 0.02, 0.45, 0.5, 0.0, 0.0, 0.1, 7000.0, 0.1, 1.5, 1.0, 0.01, 0.4, 1.0, 0.0, 0.7, 0.0],
            Category::Cymbal => [300.0, 0.0, 0.02, 1.6, 0.5, 0.0, 0.0, 0.15, 5500.0, 0.1, 1.5, 1.0, 0.01, 0.5, 1.1, 0.0, 0.65, 0.0],
            Category::Tom => [110.0, 10.0, 0.08, 0.5, 0.3, 0.2, 0.1, 0.0, 3000.0, 0.2, 1.5, 1.0, 0.01, 0.0, 1.0, 0.0, 0.85, 0.0],
            Category::Perc => [540.0, 0.0, 0.02, 0.3, 0.3, 0.1, 0.0, 0.0, 3000.0, 0.4, 1.5, 1.0, 0.01, 0.7, 1.0, 0.0, 0.7, 0.0],
            Category::Fx => [400.0, -24.0, 0.3, 1.0, 0.3, 0.0, 0.0, 0.8, 3000.0, 0.6, 1.5, 1.0, 0.01, 0.3, 1.0, 0.0, 0.7, 0.0],
        };
        let melodic = matches!(category, Category::Bass808);
        let choke = match category {
            Category::HiHat | Category::OpenHat => 1,
            _ => 0,
        };
        Patch { name: category.name().into(), category, melodic, choke, out: 0, v }
    }

    pub fn clamp(&mut self) {
        for (v, i) in self.v.iter_mut().zip(&INFO) {
            *v = if v.is_finite() { v.clamp(i.min, i.max) } else { i.min };
        }
        self.choke = self.choke.min(8);
        self.out = self.out.min(OUTS as u8 - 1);
    }

    /// The `.edrum` text.
    pub fn to_text(&self) -> String {
        let mut t = String::from("# Eros Drum sound (.edrum)\nformat = 1\n");
        t += &format!("name = {}\ncategory = {}\nmelodic = {}\nchoke = {}\nout = {}\n", self.name, self.category.name(), self.melodic, self.choke, self.out);
        for (v, i) in self.v.iter().zip(&INFO) {
            t += &format!("{} = {}\n", i.key, v);
        }
        t
    }

    /// Reads `.edrum` text; the second value counts the lines that were not understood.
    pub fn from_text(text: &str) -> (Patch, usize) {
        // The category line may come after the numbers, so it is read first: it sets the defaults the rest changes.
        let cat = text
            .lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == "category")
            .and_then(|(_, v)| Category::of(v.trim()))
            .unwrap_or(Category::Kick);
        let mut p = Patch::new(cat);
        let mut skipped = 0;
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let ok = l.split_once('=').is_some_and(|(k, v)| {
                let (k, v) = (k.trim(), v.trim());
                match k {
                    "format" | "category" => true,
                    "name" => {
                        p.name = v.into();
                        true
                    }
                    "melodic" => v.parse().map(|b| p.melodic = b).is_ok(),
                    "choke" => v.parse().map(|b| p.choke = b).is_ok(),
                    "out" => v.parse().map(|b| p.out = b).is_ok(),
                    _ => INFO.iter().position(|i| i.key == k).is_some_and(|n| v.parse().map(|x| p.v[n] = x).is_ok()),
                }
            });
            if !ok {
                skipped += 1;
            }
        }
        p.clamp();
        (p, skipped)
    }
}

/// Sixteen pads of sounds (`.edrumkit`).
#[derive(Debug, Clone, PartialEq)]
pub struct DrumKit {
    pub name: String,
    pub author: String,
    pub genre: String,
    pub pads: [Patch; PADS],
}

impl Default for DrumKit {
    fn default() -> DrumKit {
        DrumKit::factory()
    }
}

impl DrumKit {
    /// A kit with a sound in every pad.
    pub fn factory() -> DrumKit {
        use Category::*;
        let cats = [Kick, Bass808, Snare, Clap, HiHat, OpenHat, Cymbal, Tom, Tom, Tom, Perc, Perc, Fx, Snare, Clap, HiHat];
        let mut pads: [Patch; PADS] = std::array::from_fn(|i| Patch::new(cats[i]));
        pads[8].v[TUNE] = 150.0;
        pads[9].v[TUNE] = 200.0;
        pads[11].v[TUNE] = 800.0;
        pads[11].v[DECAY] = 0.15;
        pads[13].v[TUNE] = 230.0;
        pads[13].v[DECAY] = 0.14;
        pads[14].v[BURSTS] = 3.0;
        pads[15].v[TUNE] = 260.0;
        pads[15].v[CUT] = 9000.0;
        pads[15].v[DECAY] = 0.04;
        for (i, p) in pads.iter_mut().enumerate() {
            if i == 8 || i == 9 || i == 11 || i == 13 || i == 14 || i == 15 {
                p.name = format!("{} {}", p.category.name(), i + 1);
            }
        }
        DrumKit { name: "Eros Kit".into(), author: String::new(), genre: String::new(), pads }
    }

    /// The pads of each category, as (category, pad indexes) for the categories the kit uses.
    pub fn by_category(&self) -> Vec<(Category, Vec<usize>)> {
        Category::ALL
            .iter()
            .filter_map(|c| {
                let v: Vec<usize> = (0..PADS).filter(|i| self.pads[*i].category == *c).collect();
                (!v.is_empty()).then_some((*c, v))
            })
            .collect()
    }

    pub fn to_text(&self) -> String {
        let mut t = format!("# Eros Drum kit (.edrumkit)\nformat = 1\nkind = synth\nname = {}\nauthor = {}\ngenre = {}\n", self.name, self.author, self.genre);
        for (i, p) in self.pads.iter().enumerate() {
            t += &format!("[pad {}]\n{}", i + 1, p.to_text());
        }
        t
    }

    /// Reads `.edrumkit` text of the synth kind (`None` for another kind, such as a DrumPad kit of samples).
    pub fn from_text(text: &str) -> Option<(DrumKit, usize)> {
        if !text.lines().any(|l| l.trim() == "kind = synth") {
            return None;
        }
        let mut kit = DrumKit::factory();
        let mut skipped = 0;
        let mut sections: Vec<(usize, String)> = Vec::new();
        for line in text.lines() {
            let l = line.trim();
            if let Some(n) = l.strip_prefix("[pad ").and_then(|r| r.strip_suffix(']')).and_then(|n| n.parse::<usize>().ok()) {
                sections.push((n, String::new()));
            } else if let Some((_, body)) = sections.last_mut() {
                *body += line;
                body.push('\n');
            } else if let Some((k, v)) = l.split_once('=') {
                match k.trim() {
                    "name" => kit.name = v.trim().into(),
                    "author" => kit.author = v.trim().into(),
                    "genre" => kit.genre = v.trim().into(),
                    "format" | "kind" => {}
                    _ => skipped += 1,
                }
            }
        }
        for (n, body) in sections {
            if (1..=PADS).contains(&n) {
                let (p, s) = Patch::from_text(&body);
                kit.pads[n - 1] = p;
                skipped += s;
            } else {
                skipped += 1;
            }
        }
        Some((kit, skipped))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The voice

const RATIOS: [f32; 6] = [1.0, 1.4471, 1.617, 1.9265, 2.5028, 2.6637];
const MODES: [f32; 5] = [1.0, 1.593, 2.136, 2.296, 2.653];

#[derive(Clone, Copy)]
struct Voice {
    on: bool,
    /// The sound's numbers as they were when it started, and what it is.
    v: [f32; NP],
    engine: Engine,
    melodic: bool,
    t: u32,
    /// The pitch factor of this hit (melodic pads) and the note the glide runs to.
    pitch: f32,
    glide_from: f32,
    phase: [f32; 8],
    svf: [Svf; 2],
    rng: u32,
    vel: f32,
    life: f32,
    kill: f32,
    killing: bool,
    last: f32,
}

const IDLE: Voice = Voice {
    on: false,
    v: [0.0; NP],
    engine: Engine::Kick,
    melodic: false,
    t: 0,
    pitch: 1.0,
    glide_from: 1.0,
    phase: [0.0; 8],
    svf: [Svf { s1: 0.0, s2: 0.0 }; 2],
    rng: 1,
    vel: 1.0,
    life: 0.0,
    kill: 1.0,
    killing: false,
    last: 0.0,
};

fn tri(phase: f32) -> f32 {
    4.0 * (phase - (phase + 0.25).floor()).abs() - 1.0
}

fn drive(x: f32, amount: f32) -> f32 {
    if amount <= 0.001 {
        return x;
    }
    let g = 1.0 + amount * 9.0;
    (x * g).tanh() / g.tanh()
}

impl Voice {
    fn noise(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    fn start(patch: &Patch, vel: f32, pitch: f32, from: f32, seed: u32) -> Voice {
        let v = patch.v;
        let extra = if patch.category.engine() == Engine::Clap { v[BURSTS].round() * v[SPREAD] } else { 0.0 };
        Voice {
            on: true,
            v,
            engine: patch.category.engine(),
            melodic: patch.melodic,
            pitch,
            glide_from: from,
            vel,
            rng: seed | 1,
            life: v[DECAY] + extra + 0.02,
            ..IDLE
        }
    }

    /// One sample, before the pad's volume and pan.
    fn tick(&mut self, rate: f32) -> f32 {
        let s = self.t as f32 / rate;
        self.t += 1;
        let v = self.v;
        let attack = 1.0 - (-s / 0.0004).exp();
        let fall = |tau: f32| (-6.9 * s / tau.max(0.005)).exp();
        // The pitch of a melodic pad slides from the last hit's to this one's.
        let pitch = if self.melodic && v[GLIDE] > 0.0 { self.pitch + (self.glide_from - self.pitch) * (-s / (v[GLIDE] * 0.3)).exp() } else { self.pitch };
        let out = match self.engine {
            Engine::Kick => {
                let f = v[TUNE] * pitch * (v[SWEEP] / 12.0 * (-s / v[SWEEP_T]).exp()).exp2();
                self.phase[0] = (self.phase[0] + f / rate).fract();
                let body = (self.phase[0] * TAU).sin() * (1.0 - v[TONE]) + tri(self.phase[0]) * v[TONE];
                let click = self.noise() * (-s / 0.0025).exp() * v[CLICK] * 0.7;
                drive((body + click) * fall(v[DECAY]), v[DRIVE])
            }
            Engine::Snare => {
                let f = v[TUNE] * pitch * (v[SWEEP] / 12.0 * (-s / v[SWEEP_T]).exp()).exp2();
                self.phase[0] = (self.phase[0] + f / rate).fract();
                self.phase[1] = (self.phase[1] + f * v[BODY2] / rate).fract();
                let body = ((self.phase[0] * TAU).sin() + 0.5 * (self.phase[1] * TAU).sin()) * 0.66 * fall(v[DECAY] * 0.6);
                let n = self.noise();
                let g = (std::f32::consts::PI * v[CUT] / rate).tan();
                let o = self.svf[0].run(n, g, 2.0 - 1.9 * v[RESO]);
                let hiss = o.bp * 1.8 * fall(v[DECAY]);
                let click = self.noise() * (-s / 0.002).exp() * v[CLICK] * 0.5;
                drive(body * (1.0 - v[NOISE]) * 1.4 + hiss * v[NOISE] + click, v[DRIVE])
            }
            Engine::Clap => {
                let n = self.noise();
                let g = (std::f32::consts::PI * v[CUT] / rate).tan();
                let o = self.svf[0].run(n, g, 2.0 - 1.9 * v[RESO]);
                let bursts = v[BURSTS].round().max(1.0);
                let idx = (s / v[SPREAD]).floor();
                let env = if idx < bursts - 1.0 { (-(s - idx * v[SPREAD]) / 0.004).exp() } else { fall_from(s - (bursts - 1.0) * v[SPREAD], v[DECAY]) };
                drive(o.bp * 2.2 * env, v[DRIVE])
            }
            Engine::Hat => {
                let base = v[TUNE] * pitch * v[METAL];
                let mut sum = 0.0;
                let prev = self.last;
                for i in 0..6 {
                    let f = base * RATIOS[i] * (1.0 + v[FM] * 0.35 * prev);
                    self.phase[i] = (self.phase[i] + f / rate).fract();
                    sum += if self.phase[i] < 0.5 { 1.0 } else { -1.0 };
                }
                let metal = sum / 6.0;
                let mix = metal * (1.0 - v[NOISE]) + self.noise() * v[NOISE];
                let g = (std::f32::consts::PI * v[CUT] / rate).tan();
                let o = self.svf[0].run(mix, g, 2.0 - 1.9 * v[RESO]);
                self.last = metal;
                drive(o.hp * 1.4 * fall(v[DECAY]), v[DRIVE])
            }
            Engine::Tom => {
                let f = v[TUNE] * pitch * (v[SWEEP] / 12.0 * (-s / v[SWEEP_T]).exp()).exp2();
                let mut modal = 0.0;
                for (k, ratio) in MODES.iter().enumerate() {
                    self.phase[k] = (self.phase[k] + f * ratio / rate).fract();
                    let amp = if k == 0 { 1.0 } else { v[TONE].powi(k as i32) * 0.8 };
                    modal += (self.phase[k] * TAU).sin() * amp * fall(v[DECAY] / (1.0 + k as f32 * 0.6));
                }
                let cow = {
                    self.phase[5] = (self.phase[5] + f / rate).fract();
                    self.phase[6] = (self.phase[6] + f * 1.4815 / rate).fract();
                    let sq = (if self.phase[5] < 0.5 { 1.0 } else { -1.0 }) + (if self.phase[6] < 0.5 { 1.0 } else { -1.0 });
                    let g = (std::f32::consts::PI * (f * 1.9).clamp(100.0, rate * 0.45) / rate).tan();
                    self.svf[1].run(sq * 0.5, g, 2.0 - 1.9 * v[RESO]).bp * 1.6 * fall(v[DECAY])
                };
                let n = self.noise();
                let g = (std::f32::consts::PI * v[CUT] / rate).tan();
                let hiss = self.svf[0].run(n, g, 2.0 - 1.9 * v[RESO]).bp * 1.8 * fall(v[DECAY]);
                let click = self.noise() * (-s / 0.002).exp() * v[CLICK] * 0.4;
                drive(modal * 0.5 * (1.0 - v[FM]) + cow * v[FM] + hiss * v[NOISE] + click, v[DRIVE])
            }
        };
        let mut o = out * attack * self.vel;
        if self.killing {
            self.kill *= (-6.9 / (0.005 * rate)).exp();
            o *= self.kill;
            if self.kill < 0.001 {
                self.on = false;
            }
        }
        if s > self.life {
            self.on = false;
        }
        o
    }
}

fn fall_from(s: f32, decay: f32) -> f32 {
    (-6.9 * s.max(0.0) / decay.max(0.005)).exp()
}

/// The sound of a patch played once, as left and right (the pan applied): what a pad plays. `key` is the note for melodic sounds
/// (36 + pad is the sound's own pitch).
pub fn render_sound(patch: &Patch, rate: f32) -> (Vec<f32>, Vec<f32>) {
    let mut voice = Voice::start(patch, 1.0, 1.0, 1.0, 12345);
    let (mut l, mut r) = (Vec::new(), Vec::new());
    let (gl, gr) = pan_gains(patch.v[PAN], patch.v[VOL]);
    while voice.on && l.len() < (rate * 8.0) as usize {
        let x = voice.tick(rate);
        l.push(x * gl);
        r.push(x * gr);
    }
    (l, r)
}

fn pan_gains(pan: f32, vol: f32) -> (f32, f32) {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    (a.cos() * vol * std::f32::consts::SQRT_2, a.sin() * vol * std::f32::consts::SQRT_2)
}

/// The 16 pads' voices.
pub struct DrumSynth {
    rate: f32,
    kit: Box<DrumKit>,
    voices: [Voice; PADS],
    /// The pitch factor each pad last played at (for glide).
    last_pitch: [f32; PADS],
    seed: u32,
}

impl DrumSynth {
    pub fn new(rate: f32) -> DrumSynth {
        DrumSynth { rate: rate.max(8000.0), kit: Box::default(), voices: [IDLE; PADS], last_pitch: [1.0; PADS], seed: 0x9e37_79b9 }
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.max(8000.0);
    }

    pub fn kit(&self) -> &DrumKit {
        &self.kit
    }

    /// The kit the audio thread may change each block without a swap (the host's volume and pan).
    pub fn kit_mut(&mut self) -> &mut DrumKit {
        &mut self.kit
    }

    /// Takes `other` as the kit and leaves the old one for the caller to drop elsewhere. Sounds already playing finish with the
    /// numbers they started with.
    pub fn swap_kit(&mut self, other: &mut Box<DrumKit>) {
        std::mem::swap(&mut self.kit, other);
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.on).count()
    }

    pub fn playing(&self, pad: usize) -> bool {
        self.voices.get(pad).is_some_and(|v| v.on)
    }

    pub fn all_off(&mut self) {
        for v in &mut self.voices {
            v.on = false;
        }
    }

    /// A key goes down: the pad keys play their pad, and higher keys play the first melodic pad at that pitch.
    pub fn note_on(&mut self, key: u8, vel: f32) {
        let vel = vel.clamp(0.0, 1.0);
        let (pad, pitch) = match key.checked_sub(BASE_NOTE) {
            Some(n) if (n as usize) < PADS => (n as usize, 1.0),
            Some(n) => match (0..PADS).find(|i| self.kit.pads[*i].melodic) {
                // The sound's own pitch is at its pad's key; the other keys are relative to that.
                Some(i) => (i, ((n as f32 - i as f32) / 12.0).exp2()),
                None => return,
            },
            None => return,
        };
        let patch = &self.kit.pads[pad];
        let group = patch.choke;
        if group > 0 {
            for (i, v) in self.voices.iter_mut().enumerate() {
                if i != pad && v.on && self.kit.pads[i].choke == group {
                    v.killing = true;
                }
            }
        }
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let from = if patch.melodic { self.last_pitch[pad] } else { pitch };
        self.last_pitch[pad] = pitch;
        self.voices[pad] = Voice::start(patch, vel, pitch, from, self.seed);
    }

    /// Adds `outs[0].len()` frames of every pad to the outputs (L0, R0, L1, R1, ...); a pad whose output is not there goes to
    /// the main one.
    pub fn render(&mut self, outs: &mut [&mut [f32]]) {
        let frames = outs.first().map_or(0, |o| o.len());
        let n_outs = outs.len() / 2;
        for pad in 0..PADS {
            if !self.voices[pad].on {
                continue;
            }
            let patch = &self.kit.pads[pad];
            let (gl, gr) = pan_gains(patch.v[PAN], patch.v[VOL]);
            let o = if (patch.out as usize) < n_outs { patch.out as usize } else { 0 };
            for i in 0..frames {
                if !self.voices[pad].on {
                    break;
                }
                let x = self.voices[pad].tick(self.rate);
                outs[2 * o][i] += x * gl;
                outs[2 * o + 1][i] += x * gr;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Audio -> sound

/// Turns a recording into a drum sound: its category from the length, pitch and spectrum, and the numbers set to match.
/// The name is the file's.
pub fn analyze(left: &[f32], right: &[f32], rate: u32, name: &str) -> Patch {
    let n = left.len().min(right.len());
    let x: Vec<f32> = (0..n).map(|i| 0.5 * (left[i] + right[i])).collect();
    let rate_f = rate as f32;
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if n < 64 || peak < 1e-5 {
        let mut p = Patch::new(Category::Fx);
        p.name = name.into();
        return p;
    }
    // The envelope in 2 ms steps, and the hit: its first frame above a fifth of the peak.
    let step = ((rate_f * 0.002) as usize).max(1);
    let env: Vec<f32> = x.chunks(step).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).collect();
    let top = env.iter().cloned().fold(0.0f32, f32::max);
    let hit = env.iter().position(|e| *e > top * 0.2).unwrap_or(0);
    let hit_s = hit * step;
    // How long it lasts: until it is 50 dB under its loudest part (a 60 dB tail is mostly the noise floor).
    let peak_at = env.iter().position(|e| *e >= top).unwrap_or(0);
    let end = env.iter().skip(peak_at).position(|e| *e < top * 0.0032).map_or(env.len(), |p| p + peak_at);
    let dur = ((end.saturating_sub(peak_at)) * step) as f32 / rate_f * 1.2;
    // Bursts in the first 80 ms (a clap's hand claps).
    let mut bursts = 0;
    let mut last_peak = -100i32;
    let look = (0.08 / 0.002) as usize;
    for i in (hit.max(1))..(hit + look).min(env.len().saturating_sub(1)) {
        if env[i] > env[i - 1] && env[i] >= env[i + 1] && env[i] > top * 0.3 && i as i32 - last_peak >= 3 {
            let dip = env[(i.saturating_sub(4))..i].iter().cloned().fold(f32::MAX, f32::min);
            if env[i] - dip > env[i] * 0.2 || bursts == 0 {
                bursts += 1;
                last_peak = i as i32;
            }
        }
    }
    // The spectrum of the first 85 ms after the hit.
    let size = 4096usize;
    let (mut re, mut im) = (vec![0.0f64; size], vec![0.0f64; size]);
    let seg = (rate_f * 0.085) as usize;
    for i in 0..size.min(seg).min(n - hit_s) {
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / size.min(seg) as f64).cos();
        re[i] = f64::from(x[hit_s + i]) * w;
    }
    fft(&mut re, &mut im);
    let bin_hz = f64::from(rate) / size as f64;
    let power: Vec<f64> = (0..size / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect();
    let total: f64 = power.iter().sum::<f64>().max(1e-20);
    let centroid = power.iter().enumerate().map(|(k, p)| k as f64 * bin_hz * p).sum::<f64>() / total;
    let low: f64 = power.iter().enumerate().filter(|(k, _)| (*k as f64 * bin_hz) < 300.0).map(|(_, p)| p).sum::<f64>() / total;
    let body: f64 = power.iter().enumerate().filter(|(k, _)| (100.0..450.0).contains(&(*k as f64 * bin_hz))).map(|(_, p)| p).sum::<f64>() / total;
    let (lo_k, hi_k) = ((100.0 / bin_hz) as usize, (power.len() as f64 * 0.9) as usize);
    let band = &power[lo_k.min(hi_k)..hi_k];
    let flat = if band.is_empty() { 1.0 } else { (band.iter().map(|p| (p + 1e-20).ln()).sum::<f64>() / band.len() as f64).exp() / (band.iter().sum::<f64>() / band.len() as f64 + 1e-20) };
    // Pitch after the first 20 ms, and the start of a sweep from the zero crossings of the first 12 ms.
    // (the sweep of a kick is over after about 100 ms, so its pitch is read after that; short sounds are read earlier)
    let pitch_at = |t: f32| {
        let from = hit_s + (rate_f * t) as usize;
        let len = 4096.min(n.saturating_sub(from));
        (len >= 1024).then(|| crate::pitch::yin(&x[from..from + len], rate)).flatten().map(|f| f as f32)
    };
    let pitch = pitch_at(0.12).or_else(|| pitch_at(0.06)).or_else(|| pitch_at(0.02));
    let crossings = |a: usize, b: usize| -> f32 {
        let s = &x[a.min(n)..b.min(n)];
        let z = s.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        if s.len() < 8 { 0.0 } else { z as f32 / (s.len() as f32 / rate_f) }
    };
    let early = crossings(hit_s, hit_s + (rate_f * 0.012) as usize);

    let category = if low > 0.6 && pitch.is_none_or(|f| f < 115.0) {
        if dur > 0.75 { Category::Bass808 } else { Category::Kick }
    } else if centroid > 5500.0 {
        if dur < 0.2 {
            Category::HiHat
        } else if dur < 0.7 {
            Category::OpenHat
        } else {
            Category::Cymbal
        }
    } else if flat > 0.1 {
        if bursts >= 3 {
            Category::Clap
        } else if body > 0.08 {
            Category::Snare
        } else {
            Category::Clap
        }
    } else if pitch.is_some_and(|f| (60.0..500.0).contains(&f)) && dur < 1.5 {
        Category::Tom
    } else {
        Category::Perc
    };

    let mut p = Patch::new(category);
    p.name = name.into();
    p.v[DECAY] = dur.clamp(0.03, 4.0);
    let end_freq = pitch.unwrap_or(p.v[TUNE]);
    match category {
        Category::Kick | Category::Bass808 | Category::Tom => {
            p.v[TUNE] = end_freq.clamp(25.0, 600.0);
            if early > p.v[TUNE] * 1.15 {
                p.v[SWEEP] = (12.0 * (early / p.v[TUNE]).log2()).clamp(0.0, 36.0);
            } else {
                p.v[SWEEP] = 0.0;
            }
        }
        Category::Snare => {
            p.v[TUNE] = pitch.unwrap_or(190.0).clamp(100.0, 400.0);
            p.v[CUT] = (centroid as f32).clamp(800.0, 6000.0);
        }
        Category::Clap => {
            p.v[BURSTS] = (bursts as f32).clamp(1.0, 6.0);
            p.v[CUT] = (centroid as f32).clamp(600.0, 4000.0);
        }
        Category::HiHat | Category::OpenHat | Category::Cymbal => p.v[CUT] = (centroid as f32 * 0.8).clamp(3000.0, 12000.0),
        Category::Perc | Category::Fx => {
            if let Some(f) = pitch {
                p.v[TUNE] = f.clamp(100.0, 2000.0);
            }
        }
    }
    p.clamp();
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    #[test]
    fn every_category_makes_a_finite_sound_that_ends() {
        for c in Category::ALL {
            let p = Patch::new(*c);
            let (l, r) = render_sound(&p, RATE);
            assert!(l.iter().chain(&r).all(|v| v.is_finite()), "{}", c.name());
            assert!(peak(&l) > 0.05 && peak(&l) < 2.5, "{}: peak {}", c.name(), peak(&l));
            assert!(l.len() as f32 / RATE < p.v[DECAY] + 0.5, "{} lasts {} s", c.name(), l.len() as f32 / RATE);
            let tail = &l[l.len().saturating_sub(100)..];
            assert!(peak(tail) < 0.05, "{} does not fade out", c.name());
        }
    }

    #[test]
    fn a_kick_sits_on_its_tune_after_the_sweep_and_starts_higher() {
        let mut p = Patch::new(Category::Kick);
        p.v[DECAY] = 1.0;
        let (l, _) = render_sound(&p, RATE);
        let late = &l[(0.15 * RATE) as usize..(0.15 * RATE) as usize + 4096];
        let f = crate::pitch::yin(late, RATE as u32).unwrap();
        assert!((f - 52.0).abs() < 6.0, "settles at {f} Hz");
        let zc = |a: usize, b: usize| l[a..b].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32 / ((b - a) as f32 / RATE);
        assert!(zc(0, 400) > 1.5 * zc((0.2 * RATE) as usize, (0.3 * RATE) as usize), "the sweep starts higher");
        // A long decay lasts longer.
        let mut q = p.clone();
        q.v[DECAY] = 0.1;
        assert!(render_sound(&q, RATE).0.len() * 3 < l.len());
    }

    #[test]
    fn a_clap_has_bursts_a_hat_is_bright_and_drive_adds_level() {
        let (c, _) = render_sound(&Patch::new(Category::Clap), RATE);
        let env: Vec<f32> = c.chunks(48).take(40).map(peak).collect();
        let peaks = (1..env.len() - 1).filter(|i| env[*i] > env[*i - 1] && env[*i] >= env[*i + 1] && env[*i] > 0.3 * peak(&c)).count();
        assert!(peaks >= 3, "{peaks} bursts: {env:?}");
        let (h, _) = render_sound(&Patch::new(Category::HiHat), RATE);
        let diff: f32 = h.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
        let all: f32 = h.iter().map(|v| v * v).sum();
        assert!(diff > 2.0 * all, "a hat is mostly high frequencies");
        let (open, _) = render_sound(&Patch::new(Category::OpenHat), RATE);
        assert!(open.len() > 4 * h.len());
        let mut soft = Patch::new(Category::Kick);
        soft.v[DRIVE] = 0.0;
        let mut hard = soft.clone();
        hard.v[DRIVE] = 1.0;
        let rms = |p: &Patch| {
            let (l, _) = render_sound(p, RATE);
            (l.iter().map(|v| v * v).sum::<f32>() / l.len() as f32).sqrt()
        };
        assert!(rms(&hard) > rms(&soft), "drive flattens the peaks, raising the average level");
    }

    #[test]
    fn pads_play_on_their_keys_choke_each_other_and_split_to_outputs() {
        let mut d = DrumSynth::new(RATE);
        let mut kit = Box::new(DrumKit::factory());
        kit.pads[1].out = 2;
        d.swap_kit(&mut kit);
        d.note_on(BASE_NOTE + 5, 1.0); // open hat
        assert!(d.playing(5) && d.active_voices() == 1);
        d.note_on(BASE_NOTE + 4, 1.0); // closed hat cuts it
        let mut bufs = vec![vec![0.0f32; 2400]; 6];
        {
            let mut outs: Vec<&mut [f32]> = bufs.iter_mut().map(|b| b.as_mut_slice()).collect();
            d.render(&mut outs);
        }
        assert!(!d.playing(5), "the open hat is cut");
        d.note_on(BASE_NOTE + 1, 1.0); // 808 to output 3
        let mut bufs = vec![vec![0.0f32; 2400]; 6];
        {
            let mut outs: Vec<&mut [f32]> = bufs.iter_mut().map(|b| b.as_mut_slice()).collect();
            d.render(&mut outs);
        }
        assert!(peak(&bufs[4]) > 0.01 && peak(&bufs[0]) == 0.0 || peak(&bufs[0]) < peak(&bufs[4]), "the 808 is on output 3");
        // A key above the pads plays the melodic pad at that pitch; none: nothing.
        let mut d2 = DrumSynth::new(RATE);
        let mut kit = Box::new(DrumKit::factory());
        d2.swap_kit(&mut kit);
        d2.note_on(BASE_NOTE + 16 + 12, 1.0);
        assert!(d2.playing(1));
        let mut none = Box::new(DrumKit::factory());
        none.pads[1].melodic = false;
        let mut d3 = DrumSynth::new(RATE);
        d3.swap_kit(&mut none);
        d3.note_on(80, 1.0);
        assert_eq!(d3.active_voices(), 0);
    }

    #[test]
    fn a_melodic_808_follows_the_key_an_octave_up_doubles_the_pitch() {
        let freq = |semis: u8| {
            let mut d = DrumSynth::new(RATE);
            let mut kit = Box::new(DrumKit::factory());
            kit.pads[1].v[DECAY] = 2.0;
            kit.pads[1].v[SWEEP] = 0.0;
            kit.pads[1].v[GLIDE] = 0.0;
            kit.pads[1].v[DRIVE] = 0.0;
            d.swap_kit(&mut kit);
            d.note_on(BASE_NOTE + 1 + semis, 1.0);
            let mut b = vec![vec![0.0f32; 8192]; 2];
            let mut outs: Vec<&mut [f32]> = b.iter_mut().map(|x| x.as_mut_slice()).collect();
            d.render(&mut outs);
            crate::pitch::yin(&b[0][2048..6144], RATE as u32).unwrap()
        };
        let (a, b) = (freq(15), freq(27));
        assert!((b / a - 2.0).abs() < 0.08, "{a} -> {b}");
    }

    #[test]
    fn sounds_and_kits_round_trip_as_text() {
        let mut p = Patch::new(Category::Snare);
        p.name = "My snare".into();
        p.v[TUNE] = 233.5;
        p.choke = 2;
        p.out = 3;
        let (back, skipped) = Patch::from_text(&p.to_text());
        assert_eq!((skipped, &back), (0, &p));
        // Numbers out of range are clamped and unknown lines counted.
        let (q, s) = Patch::from_text("category = Tom\ndecay = 99\nwhat = 1\nname = x\n");
        assert_eq!((q.v[DECAY], s, q.category), (4.0, 1, Category::Tom));
        let mut kit = DrumKit::factory();
        kit.name = "Trap".into();
        kit.author = "me".into();
        kit.genre = "trap".into();
        kit.pads[3].v[BURSTS] = 5.0;
        let (back, skipped) = DrumKit::from_text(&kit.to_text()).unwrap();
        assert_eq!((skipped, &back), (0, &kit));
        assert!(DrumKit::from_text("format = 1\nname = samples\npad 1 sample = /x.wav\n").is_none(), "a DrumPad kit of samples is not a synth kit");
        let cats = kit.by_category();
        assert!(cats.iter().any(|(c, v)| *c == Category::Tom && v.len() == 3));
    }

    /// Renders a category's sound at 48 kHz and analyses it again.
    fn round(c: Category, tweak: impl Fn(&mut Patch)) -> Patch {
        let mut p = Patch::new(c);
        tweak(&mut p);
        let (l, r) = render_sound(&p, RATE);
        analyze(&l, &r, RATE as u32, "heard")
    }

    #[test]
    fn a_recording_becomes_a_sound_of_the_right_category_and_pitch() {
        let k = round(Category::Kick, |_| {});
        assert_eq!(k.category, Category::Kick);
        assert!((k.v[TUNE] - 52.0).abs() < 12.0, "tune {}", k.v[TUNE]);
        assert!(k.v[SWEEP] > 6.0, "sweep {}", k.v[SWEEP]);
        assert_eq!(k.name, "heard");
        assert_eq!(round(Category::Bass808, |_| {}).category, Category::Bass808);
        assert_eq!(round(Category::HiHat, |_| {}).category, Category::HiHat);
        assert_eq!(round(Category::OpenHat, |_| {}).category, Category::OpenHat);
        assert_eq!(round(Category::Cymbal, |_| {}).category, Category::Cymbal);
        assert_eq!(round(Category::Clap, |_| {}).category, Category::Clap);
        assert_eq!(round(Category::Snare, |_| {}).category, Category::Snare);
        let tom = round(Category::Tom, |p| p.v[TUNE] = 160.0);
        assert_eq!(tom.category, Category::Tom);
        assert!((tom.v[TUNE] - 160.0).abs() < 25.0, "tune {}", tom.v[TUNE]);
        // Silence and tiny clips do not panic.
        assert_eq!(analyze(&[0.0; 100], &[0.0; 100], 48000, "s").category, Category::Fx);
        let _ = analyze(&[0.5; 10], &[0.5; 10], 48000, "tiny");
    }
}
