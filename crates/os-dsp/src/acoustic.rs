// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Acoustic's plucked-string engine: a digital waveguide per string (a delay line with a loop filter, a chain of all-pass filters for
//! the stiffness of steel strings, and a tuning that accounts for all of their delays), excited by a plucked shape that has its position,
//! hardness and a contact noise; the guitar-like instruments are fretted (a chord is spread over the real strings, the hand stays
//! near its position, legato notes become hammer-ons, pull-offs and slides, and fret noise follows), and the sound goes through a body: a bank of modal resonators (size, wood,
//! microphone position) and a small natural ambience. Everything is allocated by `set_rate`; the audio thread only runs arithmetic.
//!
//! Keyswitches (notes 12 to 16, below any string): Normal, Palm mute, Harmonic, Slide, Legato.
//! A patch (`.eacoustic`) is a text of numbers, a few kilobytes at most.

use crate::voice::hz_of;

pub const MAX_STRINGS: usize = 16;
pub const MAX_FRET: i32 = 19;
/// The first keyswitch note (C0): Normal, Palm mute, Harmonic, Slide, Legato.
pub const KS_BASE: u8 = 12;
const K_AP: usize = 3;
const MODES: usize = 10;
const MIN_HZ: f32 = 20.0;
const MAX_GROUP: usize = 8;

/// How the next notes are played.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Art {
    Normal,
    PalmMute,
    Harmonic,
    Slide,
    Legato,
}

impl Art {
    pub const ALL: [Art; 5] = [Art::Normal, Art::PalmMute, Art::Harmonic, Art::Slide, Art::Legato];

    pub fn name(self) -> &'static str {
        match self {
            Art::Normal => "Normal",
            Art::PalmMute => "Palm mute",
            Art::Harmonic => "Harmonic",
            Art::Slide => "Slide",
            Art::Legato => "Legato",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Instrument {
    Nylon,
    Steel,
    Clean,
    Bass,
    Harp,
    Ukulele,
}

impl Instrument {
    pub const ALL: [Instrument; 6] = [Instrument::Nylon, Instrument::Steel, Instrument::Clean, Instrument::Bass, Instrument::Harp, Instrument::Ukulele];

    pub fn name(self) -> &'static str {
        match self {
            Instrument::Nylon => "nylon guitar",
            Instrument::Steel => "steel guitar",
            Instrument::Clean => "clean guitar",
            Instrument::Bass => "acoustic bass",
            Instrument::Harp => "harp",
            Instrument::Ukulele => "ukulele",
        }
    }

    pub fn of(name: &str) -> Option<Instrument> {
        Self::ALL.iter().copied().find(|i| i.name() == name)
    }

    /// The open strings (MIDI notes) in the order of the hand's strumming, lowest string first.
    pub fn open(self) -> &'static [u8] {
        match self {
            Instrument::Nylon | Instrument::Steel | Instrument::Clean => &[40, 45, 50, 55, 59, 64],
            Instrument::Bass => &[28, 33, 38, 43],
            Instrument::Ukulele => &[67, 60, 64, 69],
            Instrument::Harp => &[],
        }
    }

    pub fn fretted(self) -> bool {
        self != Instrument::Harp
    }

    /// How many strings can sound at once.
    pub fn voices(self) -> usize {
        if self == Instrument::Harp { MAX_STRINGS } else { self.open().len() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BodyKind {
    None,
    Dreadnought,
    Classic,
    Jumbo,
    Parlor,
    Ukulele,
    Bass,
    Harp,
}

impl BodyKind {
    pub const ALL: [BodyKind; 8] = [BodyKind::None, BodyKind::Dreadnought, BodyKind::Classic, BodyKind::Jumbo, BodyKind::Parlor, BodyKind::Ukulele, BodyKind::Bass, BodyKind::Harp];

    pub fn name(self) -> &'static str {
        match self {
            BodyKind::None => "none",
            BodyKind::Dreadnought => "dreadnought",
            BodyKind::Classic => "classic nylon",
            BodyKind::Jumbo => "jumbo",
            BodyKind::Parlor => "parlor",
            BodyKind::Ukulele => "ukulele",
            BodyKind::Bass => "bass",
            BodyKind::Harp => "harp soundboard",
        }
    }

    pub fn of(name: &str) -> Option<BodyKind> {
        Self::ALL.iter().copied().find(|i| i.name() == name)
    }

    /// (frequency scale, decay scale) of the body's modes.
    fn scales(self) -> (f32, f32) {
        match self {
            BodyKind::None | BodyKind::Dreadnought => (1.0, 1.0),
            BodyKind::Classic => (1.06, 0.9),
            BodyKind::Jumbo => (0.9, 1.15),
            BodyKind::Parlor => (1.25, 0.7),
            BodyKind::Ukulele => (2.1, 0.5),
            BodyKind::Bass => (0.6, 1.3),
            BodyKind::Harp => (0.8, 1.0),
        }
    }
}

/// The modes of a guitar-like body: (Hz, T60 s, gain): the air resonance, the plates and the higher modes.
const BODY: [(f32, f32, f32); MODES] = [
    (98.0, 0.35, 1.0),
    (196.0, 0.30, 0.9),
    (270.0, 0.25, 0.6),
    (395.0, 0.22, 0.5),
    (520.0, 0.20, 0.45),
    (680.0, 0.18, 0.35),
    (900.0, 0.15, 0.30),
    (1250.0, 0.12, 0.25),
    (1700.0, 0.10, 0.20),
    (2400.0, 0.08, 0.15),
];

// ---------------------------------------------------------------------------------------------------------------
// The patch

pub const DECAY: usize = 0;
pub const BRIGHT: usize = 1;
pub const STIFF: usize = 2;
pub const PICK: usize = 3;
pub const HARD: usize = 4;
pub const NOISE: usize = 5;
pub const FRET: usize = 6;
pub const STRUM: usize = 7;
pub const SIZE: usize = 8;
pub const WOOD: usize = 9;
pub const MIC: usize = 10;
pub const AMB: usize = 11;
pub const BODYMIX: usize = 12;
pub const SPREAD: usize = 13;
pub const DIR: usize = 14;
pub const COUNT: usize = 15;

pub struct Info {
    pub key: &'static str,
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
}

pub const INFO: [Info; COUNT] = [
    Info { key: "decay", label: "Decay", min: 0.0, max: 1.0 },
    Info { key: "bright", label: "Bright", min: 0.0, max: 1.0 },
    Info { key: "stiffness", label: "Stiffness", min: 0.0, max: 1.0 },
    Info { key: "pick_pos", label: "Pick pos", min: 0.05, max: 0.5 },
    Info { key: "hardness", label: "Hardness", min: 0.0, max: 1.0 },
    Info { key: "pick_noise", label: "Pick noise", min: 0.0, max: 1.0 },
    Info { key: "fret_noise", label: "Fret noise", min: 0.0, max: 1.0 },
    Info { key: "strum_ms", label: "Strum", min: 0.0, max: 60.0 },
    Info { key: "body_size", label: "Body size", min: -1.0, max: 1.0 },
    Info { key: "wood", label: "Wood", min: 0.0, max: 1.0 },
    Info { key: "mic", label: "Mic", min: 0.0, max: 1.0 },
    Info { key: "ambience", label: "Ambience", min: 0.0, max: 1.0 },
    Info { key: "body_mix", label: "Body", min: 0.0, max: 1.0 },
    Info { key: "spread", label: "Spread", min: 0.0, max: 1.0 },
    Info { key: "strum_dir", label: "Strum dir", min: 0.0, max: 2.0 },
];

/// A sound: the instrument, its body, and the numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    pub name: String,
    pub category: String,
    pub instrument: Instrument,
    pub body: BodyKind,
    pub v: [f32; COUNT],
}

impl Patch {
    pub fn new(i: Instrument) -> Patch {
        //            decay bright stiff pick hard noise fret strum size wood mic amb  body spread dir
        let (v, body): ([f32; COUNT], BodyKind) = match i {
            Instrument::Nylon => ([0.45, 0.45, 0.10, 0.18, 0.30, 0.25, 0.35, 14.0, 0.0, 0.45, 0.35, 0.25, 0.8, 0.5, 0.0], BodyKind::Classic),
            Instrument::Steel => ([0.60, 0.80, 0.30, 0.15, 0.75, 0.35, 0.45, 12.0, 0.0, 0.55, 0.35, 0.25, 0.8, 0.5, 0.0], BodyKind::Dreadnought),
            Instrument::Clean => ([0.70, 0.70, 0.20, 0.22, 0.60, 0.15, 0.40, 10.0, 0.0, 0.50, 0.30, 0.20, 0.2, 0.4, 0.0], BodyKind::Parlor),
            Instrument::Bass => ([0.55, 0.30, 0.50, 0.30, 0.35, 0.20, 0.30, 6.0, 0.0, 0.40, 0.30, 0.15, 0.7, 0.3, 0.0], BodyKind::Bass),
            Instrument::Harp => ([0.75, 0.55, 0.08, 0.30, 0.25, 0.10, 0.0, 25.0, 0.0, 0.50, 0.40, 0.30, 0.6, 0.7, 1.0], BodyKind::Harp),
            Instrument::Ukulele => ([0.30, 0.55, 0.08, 0.20, 0.30, 0.20, 0.25, 9.0, 0.0, 0.50, 0.35, 0.20, 0.8, 0.4, 0.0], BodyKind::Ukulele),
        };
        Patch { name: i.name().into(), category: "Guitars".into(), instrument: i, body, v }
    }

    pub fn clamp(&mut self) {
        for (v, f) in self.v.iter_mut().zip(&INFO) {
            *v = if v.is_finite() { v.clamp(f.min, f.max) } else { f.min };
        }
    }

    pub fn to_text(&self) -> String {
        let mut t = format!("# Eros Acoustic patch (.eacoustic)\nformat = 1\nname = {}\ncategory = {}\ninstrument = {}\nbody = {}\n", self.name, self.category, self.instrument.name(), self.body.name());
        for (f, v) in INFO.iter().zip(&self.v) {
            t += &format!("{} = {v}\n", f.key);
        }
        t
    }

    /// Reads `.eacoustic` text; the second value counts lines that were not understood.
    pub fn from_text(text: &str) -> (Patch, usize) {
        let mut p = Patch::new(Instrument::Nylon);
        let mut skipped = 0;
        let mut lines = Vec::new();
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            lines.push(l);
        }
        // The instrument first: it sets the defaults for what the text leaves out.
        for l in &lines {
            if let Some((k, v)) = l.split_once('=')
                && k.trim() == "instrument"
                && let Some(i) = Instrument::of(v.trim())
            {
                p = Patch::new(i);
            }
        }
        for l in lines {
            let ok = l.split_once('=').is_some_and(|(k, v)| {
                let (k, v) = (k.trim(), v.trim());
                match k {
                    "format" | "instrument" => true,
                    "name" => {
                        p.name = v.into();
                        true
                    }
                    "category" => {
                        p.category = v.into();
                        true
                    }
                    "body" => BodyKind::of(v).map(|b| p.body = b).is_some(),
                    _ => INFO.iter().position(|f| f.key == k).is_some_and(|i| v.parse::<f32>().map(|x| p.v[i] = x).is_ok()),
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

/// The patches that come with Eros Acoustic: (category, patch).
pub fn factory() -> Vec<Patch> {
    let make = |i: Instrument, name: &str, cat: &str, tweak: &[(usize, f32)]| {
        let mut p = Patch::new(i);
        p.name = name.into();
        p.category = cat.into();
        for (k, x) in tweak {
            p.v[*k] = *x;
        }
        p.clamp();
        p
    };
    vec![
        make(Instrument::Nylon, "Nylon Warm", "Guitars", &[]),
        make(Instrument::Nylon, "Nylon Bossa", "Guitars", &[(DECAY, 0.35), (BRIGHT, 0.35), (STRUM, 18.0), (PICK, 0.22)]),
        make(Instrument::Steel, "Steel Strum", "Guitars", &[]),
        make(Instrument::Steel, "Steel Bright", "Guitars", &[(BRIGHT, 0.95), (STIFF, 0.45), (MIC, 0.2)]),
        make(Instrument::Steel, "Steel Muted Folk", "Guitars", &[(DECAY, 0.35), (BRIGHT, 0.55), (STRUM, 8.0)]),
        make(Instrument::Clean, "Clean Electric", "Guitars", &[]),
        make(Instrument::Clean, "Clean Mellow Jazz", "Guitars", &[(BRIGHT, 0.4), (HARD, 0.3), (PICK, 0.3), (DECAY, 0.55)]),
        make(Instrument::Bass, "Upright Round", "Bass", &[]),
        make(Instrument::Bass, "Upright Pizz Short", "Bass", &[(DECAY, 0.3), (BRIGHT, 0.25)]),
        make(Instrument::Harp, "Harp Concert", "Harp & Ukulele", &[]),
        make(Instrument::Harp, "Harp Glassy", "Harp & Ukulele", &[(BRIGHT, 0.8), (DECAY, 0.85)]),
        make(Instrument::Ukulele, "Ukulele Sunny", "Harp & Ukulele", &[]),
    ]
}

// ---------------------------------------------------------------------------------------------------------------
// Building blocks

#[derive(Clone, Copy)]
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// A band-pass biquad (RBJ).
#[derive(Clone, Copy, Default)]
struct Band {
    b0: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Band {
    fn set(&mut self, f: f32, q: f32, rate: f32) {
        let w = std::f32::consts::TAU * (f / rate).min(0.45);
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        self.b0 = alpha / a0;
        self.a1 = -2.0 * w.cos() / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    fn tick(&mut self, x: f32) -> f32 {
        let y = self.b0 * (x - self.x2) - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// A short filtered noise burst (the pick's or the finger's contact).
#[derive(Clone, Copy, Default)]
struct Burst {
    env: f32,
    decay: f32,
    hold: u32,
    level: f32,
    band: Band,
}

impl Burst {
    fn trigger(&mut self, amp: f32, freq: f32, secs: f32, rate: f32) {
        self.env = (self.env + amp).min(1.0);
        self.decay = (-6.9 / (secs * rate)).exp();
        self.band.set(freq, 1.2, rate);
    }

    fn tick(&mut self, noise: f32) -> f32 {
        if self.env < 1e-5 && self.hold == 0 {
            return 0.0;
        }
        if self.hold > 0 {
            self.hold -= 1;
            self.env = self.env.max(self.level);
        } else {
            self.env *= self.decay;
        }
        self.band.tick(noise) * self.env * 2.0
    }
}

#[derive(Clone, Copy, Default)]
struct Res {
    c1: f32,
    c2: f32,
    b0: f32,
    y1: f32,
    y2: f32,
}

impl Res {
    fn make(f: f32, t60: f32, gain: f32, rate: f32) -> Res {
        let f = f.min(rate * 0.45);
        let r = (-6.9078 / (t60.max(0.005) * rate)).exp();
        let th = std::f32::consts::TAU * f / rate;
        Res { c1: 2.0 * r * th.cos(), c2: r * r, b0: gain * (1.0 - r) * 2.0 * th.sin(), y1: 0.0, y2: 0.0 }
    }

    fn tick(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.c1 * self.y1 - self.c2 * self.y2;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

#[derive(Clone)]
struct Comb {
    buf: Vec<f32>,
    i: usize,
    lp: f32,
}

impl Comb {
    fn new(len: usize) -> Comb {
        Comb { buf: vec![0.0; len.max(2)], i: 0, lp: 0.0 }
    }

    fn tick(&mut self, x: f32, fb: f32) -> f32 {
        let y = self.buf[self.i];
        self.lp += (y - self.lp) * 0.45;
        self.buf[self.i] = x + self.lp * fb;
        self.i = (self.i + 1) % self.buf.len();
        y
    }
}

#[derive(Clone)]
struct AllPass {
    buf: Vec<f32>,
    i: usize,
}

impl AllPass {
    fn new(len: usize) -> AllPass {
        AllPass { buf: vec![0.0; len.max(2)], i: 0 }
    }

    fn tick(&mut self, x: f32) -> f32 {
        let d = self.buf[self.i];
        let y = d - 0.5 * x;
        self.buf[self.i] = x + 0.5 * y;
        self.i = (self.i + 1) % self.buf.len();
        y
    }
}

// ---------------------------------------------------------------------------------------------------------------
// One string

#[derive(Clone)]
struct Str {
    buf: Vec<f32>,
    mask: usize,
    w: usize,
    /// The delay (samples) of the line now and where it is going.
    d: f32,
    d_target: f32,
    d_step: f32,
    prev: f32,
    a: f32,
    c: f32,
    ap_x: [f32; K_AP],
    ap_y: [f32; K_AP],
    g: f32,
    /// The loop gain while the string is being damped.
    g_damp: f32,
    damping: bool,
    kd: f32,
    mixd: f32,
    o1: f32,
    env: f32,
    active: bool,
    held: bool,
    note: u8,
    fret: i32,
    pan: f32,
    gain: f32,
    sliding: u32,
    age: u32,
}

impl Str {
    fn new(len: usize) -> Str {
        Str {
            buf: vec![0.0; len],
            mask: len - 1,
            w: 0,
            d: 100.0,
            d_target: 100.0,
            d_step: 1.0,
            prev: 0.0,
            a: 1.0,
            c: 0.0,
            ap_x: [0.0; K_AP],
            ap_y: [0.0; K_AP],
            g: 0.99,
            g_damp: 0.9,
            damping: false,
            kd: 1.0,
            mixd: 0.4,
            o1: 0.0,
            env: 0.0,
            active: false,
            held: false,
            note: 0,
            fret: 0,
            pan: 0.0,
            gain: 1.0,
            sliding: 0,
            age: 0,
        }
    }

    fn read(&self, d: f32) -> f32 {
        let pos = self.w as f32 - d + self.buf.len() as f32 * 2.0;
        let i = pos.floor();
        let f = pos - i;
        let i0 = i as usize & self.mask;
        let i1 = (i0 + 1) & self.mask;
        self.buf[i0] * (1.0 - f) + self.buf[i1] * f
    }

    fn tick(&mut self) -> f32 {
        if self.d != self.d_target {
            let diff = self.d_target - self.d;
            self.d = if diff.abs() <= self.d_step { self.d_target } else { self.d + self.d_step * diff.signum() };
        }
        let rd = self.read(self.d);
        let lp = self.a * rd + (1.0 - self.a) * self.prev;
        self.prev = rd;
        let mut s = lp;
        for k in 0..K_AP {
            let y = self.c * s + self.ap_x[k] - self.c * self.ap_y[k];
            self.ap_x[k] = s;
            self.ap_y[k] = y;
            s = y;
        }
        self.buf[self.w] = s * if self.damping { self.g_damp } else { self.g };
        self.w = (self.w + 1) & self.mask;
        let out = self.mixd * (rd - self.o1) * self.kd + (1.0 - self.mixd) * rd;
        self.o1 = rd;
        self.env += (out.abs() - self.env) * 0.002;
        self.age = self.age.saturating_add(1);
        if self.env < 2e-6 && self.age > 2000 && self.sliding == 0 {
            self.active = false;
        }
        out * self.gain
    }
}

/// The phase delay (samples) at `w` rad/sample of a filter `num / den` given as complex coefficients at e^{-jw}.
fn phase_delay(num: (f64, f64), den: (f64, f64), w: f64) -> f64 {
    let arg = num.1.atan2(num.0) - den.1.atan2(den.0);
    let arg = (arg + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    -arg / w
}

/// What a string needs to ring at `f` Hz with `art`: the loop's filters, gain and the delay that tunes it.
struct LoopSet {
    a: f32,
    c: f32,
    g: f32,
    d: f32,
}

fn loop_for(f: f32, art: Art, patch: &Patch, rate: f32) -> LoopSet {
    let p = &patch.v;
    let mut bright = p[BRIGHT];
    let mut t60 = 0.4 * 30f32.powf(p[DECAY]) * (440.0 / f).powf(0.35).clamp(0.4, 2.5);
    match art {
        Art::PalmMute => {
            bright *= 0.5;
            t60 *= 0.12;
        }
        Art::Harmonic => {
            bright = (bright + 0.2).min(1.0);
            t60 *= 1.1;
        }
        _ => {}
    }
    let a = 0.5 + 0.5 * bright.max(0.0).sqrt();
    let c = -0.45 * p[STIFF];
    let g = (-6.9078 / (t60 * f)).exp();
    let w = std::f64::consts::TAU * f64::from(f) / f64::from(rate);
    let (cw, sw) = (w.cos(), w.sin());
    let tau_lp = phase_delay((f64::from(a) + (1.0 - f64::from(a)) * cw, -(1.0 - f64::from(a)) * sw), (1.0, 0.0), w);
    let c64 = f64::from(c);
    let tau_ap = phase_delay((c64 + cw, -sw), (1.0 + c64 * cw, -c64 * sw), w) * K_AP as f64;
    let d = (f64::from(rate) / f64::from(f) - tau_lp - tau_ap).max(3.0) as f32;
    LoopSet { a, c, g, d }
}

/// The modes of the body of `p`: (Hz, T60, gain), after its kind, size and wood.
pub fn body_modes(p: &Patch) -> [(f32, f32, f32); MODES] {
    let (fs, ds) = p.body.scales();
    let size = 2f32.powf(-p.v[SIZE] * 0.5);
    let mut out = BODY;
    for (i, m) in out.iter_mut().enumerate() {
        let pos = i as f32 / (MODES - 1) as f32 * 2.0 - 1.0;
        let tilt = 2f32.powf((p.v[WOOD] - 0.5) * 2.0 * pos);
        *m = (m.0 * fs * size, m.1 * ds, m.2 * tilt);
    }
    out
}

/// The body's response, for a picture: `points` values from 50 Hz to 8 kHz (log spaced), the strongest being 1.
pub fn body_curve(p: &Patch, points: usize) -> Vec<f32> {
    let modes = body_modes(p);
    let mut v: Vec<f32> = (0..points)
        .map(|k| {
            let f = 50.0 * (8000.0f32 / 50.0).powf(k as f32 / (points.max(2) - 1) as f32);
            modes
                .iter()
                .map(|(f0, t60, g)| {
                    let q = (std::f32::consts::PI * f0 * t60 / 6.9).max(0.7);
                    g / (1.0 + (q * (f / f0 - f0 / f)).powi(2)).sqrt()
                })
                .sum::<f32>()
        })
        .collect();
    let max = v.iter().copied().fold(1e-6, f32::max);
    for x in &mut v {
        *x /= max;
    }
    if p.body == BodyKind::None || p.v[BODYMIX] <= 0.0 {
        v.fill(0.0);
    }
    v
}

// ---------------------------------------------------------------------------------------------------------------
// Which string plays what

/// The best way to play `notes` (ascending) on distinct strings: the string of each note, or `None` if they do not fit.
fn assign(open: &[u8], notes: &[u8]) -> Option<[u8; MAX_GROUP]> {
    struct Search<'a> {
        open: &'a [u8],
        notes: &'a [u8],
        cur: [u8; MAX_GROUP],
        best: Option<([u8; MAX_GROUP], f32)>,
    }
    fn go(s: &mut Search, k: usize, used: u32) {
        if k == s.notes.len() {
            let frets: Vec<i32> = (0..k).map(|i| s.notes[i] as i32 - s.open[s.cur[i] as usize] as i32).collect();
            let fretted: Vec<i32> = frets.iter().copied().filter(|f| *f > 0).collect();
            let span = match (fretted.iter().min(), fretted.iter().max()) {
                (Some(lo), Some(hi)) => hi - lo,
                _ => 0,
            };
            let cost = fretted.iter().sum::<i32>() as f32 * 0.3 + span as f32 * 3.0 + (span - 4).max(0) as f32 * 5.0;
            if s.best.is_none_or(|(_, c)| cost < c) {
                s.best = Some((s.cur, cost));
            }
            return;
        }
        for st in 0..s.open.len() {
            if used >> st & 1 == 1 {
                continue;
            }
            let fret = s.notes[k] as i32 - s.open[st] as i32;
            if !(0..=MAX_FRET).contains(&fret) {
                continue;
            }
            s.cur[k] = st as u8;
            go(s, k + 1, used | 1 << st);
        }
    }
    let mut s = Search { open, notes, cur: [0; MAX_GROUP], best: None };
    go(&mut s, 0, 0);
    s.best.map(|(a, _)| a)
}

#[derive(Clone, Copy)]
struct Pend {
    at: u32,
    string: u8,
    note: u8,
    vel: f32,
    art: Art,
}

pub struct Engine {
    rate: f32,
    patch: Patch,
    strings: Vec<Str>,
    open: [u8; MAX_STRINGS],
    nstr: usize,
    fretted: bool,
    art: Art,
    sustain: bool,
    next_down: bool,
    hand: f32,
    group: [(u8, f32); MAX_GROUP],
    ngroup: usize,
    pend: Vec<Pend>,
    rng: Rng,
    pick: Burst,
    fretn: Burst,
    body_l: [Res; MODES],
    body_r: [Res; MODES],
    body_lp: [f32; 2],
    body_lpc: f32,
    combs: [[Comb; 4]; 2],
    aps: [[AllPass; 2]; 2],
    amb_fb: f32,
}

const COMB_MS: [[f32; 4]; 2] = [[29.7, 37.1, 41.1, 43.7], [30.4, 36.3, 42.0, 44.9]];
const AP_MS: [[f32; 2]; 2] = [[5.0, 1.7], [5.3, 1.9]];

impl Engine {
    pub fn new(rate: f32) -> Engine {
        let patch = Patch::new(Instrument::Nylon);
        let mut e = Engine {
            rate: 0.0,
            patch: patch.clone(),
            strings: Vec::new(),
            open: [0; MAX_STRINGS],
            nstr: 0,
            fretted: true,
            art: Art::Normal,
            sustain: false,
            next_down: true,
            hand: 5.0,
            group: [(0, 0.0); MAX_GROUP],
            ngroup: 0,
            pend: Vec::with_capacity(32),
            rng: Rng(0x2545_F491),
            pick: Burst::default(),
            fretn: Burst::default(),
            body_l: [Res::default(); MODES],
            body_r: [Res::default(); MODES],
            body_lp: [0.0; 2],
            body_lpc: 0.3,
            combs: std::array::from_fn(|_| std::array::from_fn(|_| Comb::new(2))),
            aps: std::array::from_fn(|_| std::array::from_fn(|_| AllPass::new(2))),
            amb_fb: 0.5,
        };
        e.set_rate(rate);
        e.configure(&patch);
        e
    }

    /// Allocates everything that depends on the sample rate. Not for the audio thread.
    pub fn set_rate(&mut self, rate: f32) {
        let rate = rate.clamp(8000.0, 384_000.0);
        if rate == self.rate {
            return;
        }
        self.rate = rate;
        let len = ((rate / MIN_HZ) as usize + 8).next_power_of_two();
        self.strings = (0..MAX_STRINGS).map(|_| Str::new(len)).collect();
        let ms = |m: f32| (m * 0.001 * rate) as usize;
        for ch in 0..2 {
            for k in 0..4 {
                self.combs[ch][k] = Comb::new(ms(COMB_MS[ch][k]));
            }
            for k in 0..2 {
                self.aps[ch][k] = AllPass::new(ms(AP_MS[ch][k]));
            }
        }
        self.all_off();
        let p = self.patch.clone();
        self.update_body(&p);
    }

    fn configure(&mut self, p: &Patch) {
        let inst = p.instrument;
        self.nstr = inst.voices();
        self.fretted = inst.fretted();
        self.open = [0; MAX_STRINGS];
        for (i, o) in inst.open().iter().enumerate() {
            self.open[i] = *o;
        }
        let n = self.nstr.max(1) as f32;
        for (i, s) in self.strings.iter_mut().enumerate() {
            s.pan = ((i as f32 + 0.5) / n * 2.0 - 1.0).clamp(-1.0, 1.0);
        }
    }

    pub fn patch(&self) -> &Patch {
        &self.patch
    }

    /// Takes a patch. A different instrument silences the strings; the same one changes only what the numbers change.
    pub fn set_patch(&mut self, p: &Patch) {
        if p.v == self.patch.v && p.instrument == self.patch.instrument && p.body == self.patch.body {
            return;
        }
        let new_inst = p.instrument != self.patch.instrument;
        let body_changed = p.body != self.patch.body || p.v[SIZE] != self.patch.v[SIZE] || p.v[WOOD] != self.patch.v[WOOD] || p.v[MIC] != self.patch.v[MIC];
        // The numbers only: copying the names would allocate, and this runs on the audio thread.
        self.patch.v = p.v;
        self.patch.instrument = p.instrument;
        self.patch.body = p.body;
        if new_inst {
            self.all_off();
            self.configure(p);
        }
        if body_changed || new_inst {
            self.update_body(p);
        }
        self.amb_fb = 0.55 + 0.25 * p.v[AMB];
    }

    fn update_body(&mut self, p: &Patch) {
        for (i, (f, t60, g)) in body_modes(p).iter().enumerate() {
            self.body_l[i] = Res::make(*f, *t60, *g, self.rate);
            self.body_r[i] = Res::make(*f * 1.011, *t60, *g, self.rate);
        }
        // a distant microphone hears less of the highs
        let cutoff = 12000.0 - 8000.0 * p.v[MIC];
        self.body_lpc = 1.0 - (-std::f32::consts::TAU * cutoff / self.rate).exp();
    }

    pub fn all_off(&mut self) {
        for s in &mut self.strings {
            s.buf.fill(0.0);
            s.active = false;
            s.held = false;
            s.env = 0.0;
            s.prev = 0.0;
            s.o1 = 0.0;
            s.ap_x = [0.0; K_AP];
            s.ap_y = [0.0; K_AP];
            s.sliding = 0;
        }
        self.pend.clear();
        self.ngroup = 0;
    }

    pub fn articulation(&self) -> Art {
        self.art
    }

    pub fn set_articulation(&mut self, a: Art) {
        self.art = a;
    }

    /// How many strings are ringing.
    pub fn sounding(&self) -> usize {
        self.strings.iter().filter(|s| s.active).count()
    }

    /// For the editor's picture: (amplitude, Hz, key down) of each string.
    pub fn string_state(&self, i: usize) -> (f32, f32, bool) {
        self.strings.get(i).map_or((0.0, 0.0, false), |s| (if s.active { s.env } else { 0.0 }, hz_of(s.note), s.held))
    }

    pub fn string_count(&self) -> usize {
        self.nstr
    }

    pub fn set_sustain(&mut self, on: bool) {
        self.sustain = on;
        if !on {
            for s in &mut self.strings {
                if s.active && !s.held {
                    s.damping = true;
                }
            }
        }
    }

    // ----- notes

    /// A note-on. Notes that arrive together form a chord: call `flush` before time moves on.
    pub fn note_on(&mut self, note: u8, vel: f32) {
        if (KS_BASE..KS_BASE + 5).contains(&note) {
            self.art = Art::ALL[(note - KS_BASE) as usize];
            return;
        }
        if self.ngroup < MAX_GROUP {
            self.group[self.ngroup] = (note, vel.clamp(0.0, 1.0));
            self.ngroup += 1;
        }
    }

    pub fn note_off(&mut self, note: u8) {
        for s in &mut self.strings {
            if s.active && s.held && s.note == note {
                s.held = false;
                if !self.sustain {
                    s.damping = true;
                }
            }
        }
    }

    /// Plays the notes collected since the last flush.
    pub fn flush(&mut self) {
        let n = self.ngroup;
        self.ngroup = 0;
        if n == 0 {
            return;
        }
        let mut g = self.group;
        g[..n].sort_by_key(|x| x.0);
        if n == 1 {
            self.single(g[0].0, g[0].1);
            return;
        }
        if !self.fretted {
            // a harp: every note its own string, spread in time
            self.spread(&g[..n].iter().map(|(note, v)| (0usize, *note, *v)).collect::<Vec<_>>());
            return;
        }
        let mut notes: Vec<(u8, f32)> = g[..n].to_vec();
        while notes.len() > self.nstr {
            notes.remove(1.min(notes.len() - 1));
        }
        loop {
            let ns: Vec<u8> = notes.iter().map(|x| x.0).collect();
            if let Some(a) = assign(&self.open[..self.nstr], &ns) {
                let plan: Vec<(usize, u8, f32)> = notes.iter().enumerate().map(|(i, (note, v))| (a[i] as usize, *note, *v)).collect();
                self.spread(&plan);
                return;
            }
            if notes.len() <= 1 {
                if let Some((note, v)) = notes.first() {
                    self.single(*note, *v);
                }
                return;
            }
            // a note that no string can reach with the others: the inner ones go first
            notes.remove(1.min(notes.len() - 1));
        }
    }

    /// Strums `plan` (string, note, velocity) in the strum's direction.
    fn spread(&mut self, plan: &[(usize, u8, f32)]) {
        let mut order: Vec<usize> = (0..plan.len()).collect();
        if self.fretted {
            order.sort_by_key(|i| plan[*i].0);
        }
        let dir = self.patch.v[DIR].round() as i32;
        let down = match dir {
            1 => true,
            2 => false,
            _ => {
                let d = self.next_down;
                self.next_down = !self.next_down;
                d
            }
        };
        if !down {
            order.reverse();
        }
        let gap = self.patch.v[STRUM] * 0.001 * self.rate;
        let n = order.len();
        for (k, i) in order.into_iter().enumerate() {
            let (mut string, note, vel) = plan[i];
            if !self.fretted {
                string = self.free_string();
                // claim it now so the next note of the chord takes another
                self.strings[string].active = true;
                self.strings[string].age = 0;
            }
            // a down-stroke leans on the bass strings, an up-stroke on the treble ones
            let lean = if n > 1 { 1.0 - 0.12 * (k as f32 / (n - 1) as f32) } else { 1.0 };
            let jitter = 1.0 + 0.05 * self.rng.next();
            let at = (k as f32 * gap * (1.0 + 0.1 * self.rng.next())) as u32;
            if self.pend.len() < self.pend.capacity() {
                self.pend.push(Pend { at, string: string as u8, note, vel: (vel * lean * jitter).clamp(0.0, 1.0), art: self.art });
            }
        }
    }

    fn free_string(&self) -> usize {
        let mut best = (0usize, u32::MAX);
        for (i, s) in self.strings.iter().enumerate().take(self.nstr) {
            if !s.active {
                return i;
            }
            let score = if s.held { u32::MAX - 1 } else { s.age };
            let rank = u32::MAX - score;
            if best.1 == u32::MAX || rank < best.1 {
                best = (i, rank);
            }
        }
        best.0
    }

    fn single(&mut self, note: u8, vel: f32) {
        if !self.fretted {
            let string = self.free_string();
            self.strings[string].active = true;
            self.strings[string].age = 0;
            self.pend.push(Pend { at: 0, string: string as u8, note, vel, art: self.art });
            return;
        }
        // legato: a note while another is held, within reach of the same string
        if matches!(self.art, Art::Legato | Art::Slide) {
            let found = (0..self.nstr).find(|&i| {
                let s = &self.strings[i];
                let fret = note as i32 - self.open[i] as i32;
                s.active && s.held && s.note != note && (note as i32 - s.note as i32).abs() <= 7 && (0..=MAX_FRET).contains(&fret)
            });
            if let Some(i) = found {
                self.pend.push(Pend { at: 0, string: i as u8, note, vel, art: self.art });
                return;
            }
        }
        // the string: near the hand, idle if possible
        let mut best = (usize::MAX, f32::MAX);
        for i in 0..self.nstr {
            let fret = note as i32 - self.open[i] as i32;
            if !(0..=MAX_FRET).contains(&fret) {
                continue;
            }
            let s = &self.strings[i];
            let busy = if s.active && s.held { 6.0 } else if s.active { 1.5 } else { 0.0 };
            let cost = (fret as f32 - self.hand).abs() + fret as f32 * 0.3 + busy;
            if cost < best.1 {
                best = (i, cost);
            }
        }
        if best.0 != usize::MAX {
            self.pend.push(Pend { at: 0, string: best.0 as u8, note, vel, art: self.art });
        }
    }

    fn fire(&mut self, p: Pend) {
        let rate = self.rate;
        let i = p.string as usize;
        if i >= self.strings.len() {
            return;
        }
        let fretted = self.fretted;
        let fret = if fretted { p.note as i32 - self.open[i] as i32 } else { 0 };
        let patch_v = self.patch.v;
        let legato = fretted && self.strings[i].active && self.strings[i].held && self.strings[i].note != p.note && matches!(p.art, Art::Legato | Art::Slide);
        let f_note = hz_of(p.note);
        let f_string = if p.art == Art::Harmonic { f_note * 0.5 } else { f_note };
        let ls = loop_for(f_string, p.art, &self.patch, rate);
        let old_note = self.strings[i].note;
        let s = &mut self.strings[i];
        s.a = ls.a;
        s.c = ls.c;
        s.g = ls.g;
        s.g_damp = (ls.g * 0.9).min(0.985);
        s.damping = false;
        s.kd = (1.0 / (2.0 * (std::f32::consts::PI * f_string / rate).sin())).clamp(1.0, 80.0);
        s.mixd = 0.3 + 0.5 * patch_v[HARD];
        s.note = p.note;
        s.fret = fret;
        s.held = true;
        s.active = true;
        s.age = 0;
        s.gain = 0.5 * (0.25 + 0.75 * p.vel).powf(1.3) * if p.art == Art::PalmMute { 0.8 } else { 1.0 };
        if self.fretted {
            self.hand += (fret as f32 - self.hand) * 0.5;
        }
        if legato {
            let interval = (p.note as i32 - old_note as i32).abs() as f32;
            if p.art == Art::Slide {
                let secs = 0.06 + 0.012 * interval;
                let n = secs * rate;
                s.d_step = (ls.d - s.d).abs() / n;
                s.d_target = ls.d;
                s.sliding = n as u32;
                self.fretn.level = 0.25 * patch_v[FRET];
                self.fretn.hold = n as u32;
                self.fretn.trigger(0.2 * patch_v[FRET], 3500.0, 0.05, rate);
            } else {
                // hammer-on or pull-off: the string is shortened or lengthened at once, a pull-off with a little pluck
                s.d = ls.d;
                s.d_target = ls.d;
                if p.note < old_note {
                    excite(s, ls.d, &patch_v, p.vel * 0.5, &mut self.rng);
                }
                self.fretn.trigger((0.1 + 0.02 * interval) * patch_v[FRET], 4000.0, 0.02, rate);
            }
            return;
        }
        s.d = ls.d;
        s.d_target = ls.d;
        s.sliding = 0;
        let (vel, art) = (p.vel, p.art);
        let pick = patch_v[PICK];
        let hard = patch_v[HARD];
        excite_full(s, ls.d, &patch_v, vel, art, pick, &mut self.rng);
        self.pick.trigger(patch_v[NOISE] * (0.2 + 0.8 * vel) * 0.1, 1800.0 + 3000.0 * hard, 0.012, rate);
        if fret > 0 && fretted {
            self.fretn.trigger(0.3 * patch_v[FRET] * (0.3 + vel) * 0.1, 4200.0, 0.025, rate);
        }
    }

    // ----- sound

    pub fn tick(&mut self) -> (f32, f32) {
        let mut i = 0;
        while i < self.pend.len() {
            if self.pend[i].at == 0 {
                let p = self.pend.swap_remove(i);
                self.fire(p);
            } else {
                self.pend[i].at -= 1;
                i += 1;
            }
        }
        let spread = self.patch.v[SPREAD];
        let (mut l, mut r, mut mono) = (0.0, 0.0, 0.0);
        for s in &mut self.strings {
            if !s.active {
                continue;
            }
            let y = s.tick();
            if s.sliding > 0 {
                s.sliding -= 1;
            }
            mono += y;
            let pan = s.pan * spread;
            let a = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            l += y * a.cos();
            r += y * a.sin();
        }
        let nz = self.rng.next();
        let contact = self.pick.tick(nz) + self.fretn.tick(nz);
        mono += contact;
        l += contact * 0.7;
        r += contact * 0.7;
        // the body
        let p = &self.patch.v;
        let mut bl = 0.0;
        let mut br = 0.0;
        if p[BODYMIX] > 0.0 && self.patch.body != BodyKind::None {
            for k in 0..MODES {
                bl += self.body_l[k].tick(mono);
                br += self.body_r[k].tick(mono);
            }
            self.body_lp[0] += (bl - self.body_lp[0]) * self.body_lpc;
            self.body_lp[1] += (br - self.body_lp[1]) * self.body_lpc;
            bl = self.body_lp[0];
            br = self.body_lp[1];
        }
        let bm = p[BODYMIX] * (1.3 - 0.6 * p[MIC]);
        let dry = 1.0 - 0.45 * p[BODYMIX];
        let mut out = [l * dry + bl * bm * 4.0, r * dry + br * bm * 4.0];
        // the natural ambience
        let amb = p[AMB];
        if amb > 0.0 {
            let send = (out[0] + out[1]) * 0.5 * (0.2 + 0.8 * p[MIC]);
            for (ch, o) in out.iter_mut().enumerate() {
                let mut w = 0.0;
                for c in &mut self.combs[ch] {
                    w += c.tick(send, self.amb_fb);
                }
                for a in &mut self.aps[ch] {
                    w = a.tick(w);
                }
                *o += w * amb * 0.12;
            }
        }
        (soft(out[0]), soft(out[1]))
    }

    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let (a, b) = self.tick();
            *l += a;
            *r += b;
        }
    }
}

fn soft(x: f32) -> f32 {
    if x.abs() < 0.5 { x } else { x.signum() * (0.5 + (1.0 - (-(x.abs() - 0.5) * 2.0).exp()) * 0.5) }
}

/// Writes the plucked shape into the string: a triangle that peaks at the pick position, softened by the hardness and the
/// velocity, plus a noise. The string is cleared first.
fn excite_full(s: &mut Str, d: f32, p: &[f32; COUNT], vel: f32, art: Art, pick: f32, rng: &mut Rng) {
    s.buf.fill(0.0);
    s.prev = 0.0;
    s.o1 = 0.0;
    s.ap_x = [0.0; K_AP];
    s.ap_y = [0.0; K_AP];
    let pick = if art == Art::Harmonic { 0.2 } else { pick };
    excite_into(s, d, p, vel, pick, rng, art == Art::PalmMute, art == Art::Harmonic);
}

fn excite(s: &mut Str, d: f32, p: &[f32; COUNT], vel: f32, rng: &mut Rng) {
    excite_into(s, d, p, vel, p[PICK], rng, false, false);
}

#[allow(clippy::too_many_arguments)]
fn excite_into(s: &mut Str, d: f32, p: &[f32; COUNT], vel: f32, pick: f32, rng: &mut Rng, dull: bool, harmonic: bool) {
    let n = (d as usize).clamp(4, s.buf.len() - 1);
    let (w, len, mask) = (s.w, s.buf.len(), s.mask);
    let idx = move |i: usize| (w + len - n + i) & mask;
    let hard = p[HARD];
    // the triangle
    for i in 0..n {
        let x = i as f32 / n as f32;
        let tri = if x < pick { x / pick } else { (1.0 - x) / (1.0 - pick) };
        let k = idx(i);
        s.buf[k] += tri;
    }
    // the noise of the pick or the nail, shaped by the same position
    let nz = p[NOISE] * hard * 0.3;
    if nz > 0.0 {
        let mut lp = 0.0;
        for i in 0..n {
            lp += (rng.next() - lp) * 0.5;
            let k = idx(i);
            s.buf[k] += lp * nz;
        }
    }
    // a natural harmonic: touching the middle of the string leaves only the even harmonics
    if harmonic {
        for i in 0..n / 2 {
            let (a, b) = (idx(i), idx(i + n / 2));
            let v = s.buf[a] + s.buf[b];
            s.buf[a] = v;
            s.buf[b] = v;
        }
    }
    // soften: harder and louder is brighter
    let cs = if dull { 0.1 } else { 0.12 + 0.88 * (hard * (0.4 + 0.6 * vel)).clamp(0.0, 1.0) };
    let mut acc = s.buf[idx(0)];
    for i in 0..n {
        let k = idx(i);
        acc += (s.buf[k] - acc) * cs;
        s.buf[k] = acc;
    }
    for i in (0..n).rev() {
        let k = idx(i);
        acc += (s.buf[k] - acc) * cs;
        s.buf[k] = acc;
    }
    // no DC: a string does not keep an offset
    let mean = (0..n).map(|i| s.buf[idx(i)]).sum::<f32>() / n as f32;
    let amp = 0.8 * vel.max(0.05);
    let peak = (0..n).map(|i| (s.buf[idx(i)] - mean).abs()).fold(1e-6, f32::max);
    for i in 0..n {
        let k = idx(i);
        s.buf[k] = (s.buf[k] - mean) / peak * amp;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitch::yin;

    const SR: f32 = 44100.0;

    fn run(e: &mut Engine, secs: f32) -> (Vec<f32>, Vec<f32>) {
        let n = (secs * SR) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        e.flush();
        e.render(&mut l, &mut r);
        (l, r)
    }

    /// The size of the component at `hz` in `x` (one DFT bin).
    fn mag(x: &[f32], hz: f64) -> f64 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            let w = std::f64::consts::TAU * hz * i as f64 / 44100.0;
            re += f64::from(*v) * w.cos();
            im += f64::from(*v) * w.sin();
        }
        (re * re + im * im).sqrt()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    fn engine(i: Instrument) -> Engine {
        let mut e = Engine::new(SR);
        e.set_patch(&Patch::new(i));
        e
    }

    #[test]
    fn every_note_rings_at_its_pitch_even_with_stiff_strings() {
        for inst in [Instrument::Nylon, Instrument::Steel, Instrument::Bass, Instrument::Harp] {
            let lo = if inst == Instrument::Bass { 28 } else { 40 };
            for note in [lo, lo + 12, lo + 24] {
                let mut e = engine(inst);
                e.note_on(note, 0.8);
                let (l, _) = run(&mut e, 1.0);
                let want = f64::from(hz_of(note));
                let f = yin(&l[8000..8000 + 8192], 44100).unwrap_or(0.0);
                assert!((f / want - 1.0).abs() < 0.015, "{inst:?} note {note}: {f} Hz instead of {want}");
            }
        }
    }

    #[test]
    fn the_sound_is_finite_in_range_and_decays() {
        for inst in Instrument::ALL {
            for art in Art::ALL {
                let mut e = engine(inst);
                e.set_articulation(art);
                let lo = inst.open().iter().copied().min().unwrap_or(40);
                for n in [lo + 7, lo + 12, lo + 16, lo + 19] {
                    e.note_on(n, 1.0);
                }
                let (l, r) = run(&mut e, 2.0);
                assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() <= 1.0), "{inst:?} {art:?}");
                let early = rms(&l[2000..12000]);
                let late = rms(&l[l.len() - 10000..]);
                assert!(early > 0.005, "{inst:?} {art:?}: silent ({early})");
                assert!(late < early, "{inst:?} {art:?}: it does not decay");
            }
        }
    }

    #[test]
    fn a_chord_takes_distinct_strings_within_reach_and_drops_what_cannot_be_played() {
        let open = Instrument::Steel.open();
        let e_major = [40u8, 47, 52, 56, 59, 64];
        let a = assign(open, &e_major).expect("an open E chord fits");
        let mut strings: Vec<u8> = a[..6].to_vec();
        strings.sort_unstable();
        strings.dedup();
        assert_eq!(strings.len(), 6, "six notes on six different strings");
        for (i, n) in e_major.iter().enumerate() {
            let fret = *n as i32 - open[a[i] as usize] as i32;
            assert!((0..=MAX_FRET).contains(&fret));
        }
        // two notes an octave and a bit below the lowest string cannot be played
        assert!(assign(open, &[30, 40]).is_none());
        // seven notes: the engine plays six strings
        let mut e = engine(Instrument::Steel);
        for n in [40u8, 45, 50, 55, 59, 64, 67] {
            e.note_on(n, 0.8);
        }
        run(&mut e, 0.3);
        assert!(e.sounding() <= 6);
        // a ukulele's re-entrant tuning: a C chord
        let uke = Instrument::Ukulele.open();
        assert!(assign(uke, &[60, 64, 67, 72]).is_some());
    }

    #[test]
    fn a_strum_spreads_the_notes_in_time_down_then_up() {
        let mut e = engine(Instrument::Steel);
        let mut p = Patch::new(Instrument::Steel);
        p.v[STRUM] = 30.0;
        p.v[NOISE] = 0.0;
        e.set_patch(&p);
        let chord = [40u8, 47, 52, 56, 59, 64];
        let onsets = |e: &mut Engine| -> Vec<u8> {
            for n in chord {
                e.note_on(n, 0.8);
            }
            e.flush();
            let mut order = Vec::new();
            for _ in 0..(0.3 * SR) as usize {
                e.tick();
                for i in 0..6 {
                    let (amp, hz, _) = e.string_state(i);
                    if amp > 0.0001 && !order.contains(&(i as u8)) {
                        let _ = hz;
                        order.push(i as u8);
                    }
                }
            }
            order
        };
        let down = onsets(&mut e);
        e.all_off();
        let up = onsets(&mut e);
        assert_eq!(down.len(), 6, "{down:?}");
        assert!(down.windows(2).all(|w| w[0] < w[1]), "a down-stroke goes from the low strings up: {down:?}");
        assert!(up.windows(2).all(|w| w[0] > w[1]), "an up-stroke goes the other way: {up:?}");
    }

    #[test]
    fn legato_is_a_hammer_on_on_the_same_string_and_a_slide_glides() {
        let mut e = engine(Instrument::Steel);
        e.set_articulation(Art::Legato);
        e.note_on(57, 0.8);
        let (_, _) = run(&mut e, 0.5);
        e.note_on(59, 0.8);
        let (l, _) = run(&mut e, 0.8);
        assert_eq!(e.sounding(), 1, "the same string");
        let f = yin(&l[4000..4000 + 8192], 44100).unwrap_or(0.0);
        assert!((f / f64::from(hz_of(59)) - 1.0).abs() < 0.03, "{f} Hz");
        // slide: the pitch is in between during the glide
        let mut e = engine(Instrument::Steel);
        e.set_articulation(Art::Slide);
        e.note_on(55, 0.8);
        run(&mut e, 0.4);
        e.note_on(62, 0.8);
        let (l, _) = run(&mut e, 1.0);
        let end = yin(&l[(0.8 * SR) as usize..(0.8 * SR) as usize + 8192], 44100).unwrap_or(0.0);
        let (f55, f62) = (f64::from(hz_of(55)), f64::from(hz_of(62)));
        let start = &l[..(0.03 * SR) as usize];
        assert!(mag(start, f55) > mag(start, f62), "at the start of the slide the old pitch still dominates");
        let late = &l[(0.5 * SR) as usize..(0.5 * SR) as usize + 4096];
        assert!(mag(late, f62) > 3.0 * mag(late, f55), "afterwards the new pitch");
        assert!((end / f64::from(hz_of(62)) - 1.0).abs() < 0.03, "end {end}");
    }

    #[test]
    fn keyswitches_set_the_articulation_without_sounding() {
        let mut e = engine(Instrument::Steel);
        e.note_on(KS_BASE + 1, 1.0);
        assert_eq!(e.articulation(), Art::PalmMute);
        let (l, _) = run(&mut e, 0.2);
        assert!(rms(&l) < 1e-6, "a keyswitch is silent");
        // a palm mute dies faster than an open note
        let tail = |art: Art| {
            let mut e = engine(Instrument::Steel);
            e.set_articulation(art);
            e.note_on(52, 0.8);
            let (l, _) = run(&mut e, 1.2);
            rms(&l[(0.7 * SR) as usize..])
        };
        assert!(tail(Art::PalmMute) < 0.3 * tail(Art::Normal));
    }

    #[test]
    fn a_harmonic_sounds_the_written_note_and_is_thinner_than_an_open_one() {
        let mut e = engine(Instrument::Steel);
        e.set_articulation(Art::Harmonic);
        e.note_on(64, 0.8);
        let (l, _) = run(&mut e, 1.0);
        let w = &l[8000..8000 + 8192];
        let (m1, m2) = (mag(w, f64::from(hz_of(64)) / 2.0), mag(w, f64::from(hz_of(64))));
        assert!(m2 > 5.0 * m1, "the written note must dominate the string's fundamental: {m1} against {m2}");
    }

    #[test]
    fn the_body_changes_the_sound_and_a_note_released_is_damped() {
        let play = |body: BodyKind| {
            let mut e = Engine::new(SR);
            let mut p = Patch::new(Instrument::Steel);
            p.body = body;
            p.v[AMB] = 0.0;
            e.set_patch(&p);
            e.note_on(45, 0.8);
            run(&mut e, 0.6).0
        };
        let (a, b) = (play(BodyKind::None), play(BodyKind::Dreadnought));
        let diff: f32 = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len() as f32;
        assert!(diff > 1e-3, "the body must be heard ({diff})");
        let ratio = rms(&b[4000..]) / rms(&a[4000..]);
        assert!((0.3..4.0).contains(&ratio), "the body keeps the level in range ({ratio})");
        // damping
        let mut e = engine(Instrument::Steel);
        e.note_on(52, 0.8);
        run(&mut e, 0.3);
        e.note_off(52);
        let (l, _) = run(&mut e, 0.6);
        assert!(rms(&l[(0.4 * SR) as usize..]) < 0.2 * rms(&l[..2000]));
        // with the pedal it rings on
        let mut e = engine(Instrument::Steel);
        e.set_sustain(true);
        e.note_on(52, 0.8);
        run(&mut e, 0.3);
        e.note_off(52);
        let (l, _) = run(&mut e, 0.6);
        assert!(rms(&l[(0.4 * SR) as usize..]) > 0.1 * rms(&l[..2000]));
    }

    #[test]
    fn a_patch_survives_its_text_and_the_factory_ones_are_valid() {
        for p in factory() {
            let (back, skipped) = Patch::from_text(&p.to_text());
            assert_eq!(skipped, 0);
            assert_eq!(back, p);
            assert!(p.to_text().len() < 2000, "a patch is a few kilobytes at most");
        }
        let (p, skipped) = Patch::from_text("instrument = harp\ndecay = 9\nnonsense = 1\nbody = jumbo");
        assert_eq!(skipped, 1);
        assert_eq!(p.instrument, Instrument::Harp);
        assert_eq!(p.v[DECAY], 1.0);
        assert_eq!(p.body, BodyKind::Jumbo);
        assert_eq!(p.v[STRUM], Patch::new(Instrument::Harp).v[STRUM], "the instrument's defaults stay for what the text leaves out");
    }
}
