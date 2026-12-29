// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros Voice engine: a singing voice from a source and a filter, no samples and no neural model. A glottal pulse (with
//! breath noise) feeds five formant filters whose frequencies glide from one phoneme to the next; consonants are noise
//! bands, bursts and nasal or liquid formants. A sung syllable ("la", "mi", "pra", "chá") has its consonants before and after
//! the vowel, and the vowel lasts as long as the note. A voice (`Voicing`, saved as `.evoice`) sets the size of the vocal tract
//! (formant shift), breathiness, growl, brightness and vibrato (free or synced to the tempo). `extract` reads a recording and
//! sets a voice to match it, keeping none of the audio.
//!
//! It is a formant synthesizer: clearly a voice, not a human one, and the letter rules are those of Portuguese-like spelling
//! (which Spanish, Italian and much of English singing syllables also fit).

use std::f32::consts::{PI, TAU};

use crate::synth::Svf;

/// The sounds: how a phoneme is made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Vowel,
    /// A fricative (noise band; voiced or not).
    Fricative,
    Nasal,
    Liquid,
    /// A stop: a closure, a burst of noise, and aspiration after it when voiceless.
    Plosive,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ph {
    pub sym: char,
    pub kind: Kind,
    pub voiced: bool,
    /// Formant frequencies, bandwidths and levels (Hz, Hz, 0..1).
    pub f: [f32; 5],
    pub bw: [f32; 5],
    pub a: [f32; 5],
    /// The noise band (centre and width in Hz, level).
    pub nf: f32,
    pub nbw: f32,
    pub na: f32,
    /// How long it lasts when it is not the vowel (s).
    pub dur: f32,
}

const BW: [f32; 5] = [60.0, 90.0, 120.0, 150.0, 200.0];
const AMP: [f32; 5] = [1.0, 0.55, 0.3, 0.16, 0.08];
const NONE: Ph = Ph { sym: ' ', kind: Kind::Vowel, voiced: true, f: [500.0, 1500.0, 2500.0, 3300.0, 3750.0], bw: BW, a: AMP, nf: 0.0, nbw: 0.0, na: 0.0, dur: 0.0 };

fn vowel(sym: char, f1: f32, f2: f32, f3: f32) -> Ph {
    Ph { sym, f: [f1, f2, f3, 3300.0, 3750.0], ..NONE }
}

/// The phoneme for a letter of the sound alphabet used here (`ʃ` is "x", `ʒ` is "j").
pub fn phoneme(c: char) -> Option<Ph> {
    let voiced_noise = |sym, nf, nbw, dur| Ph { sym, kind: Kind::Fricative, voiced: true, f: [350.0, 1500.0, 2500.0, 3300.0, 3750.0], a: [0.5, 0.2, 0.1, 0.05, 0.02], nf, nbw, na: 0.9, dur, ..NONE };
    let plain_noise = |sym, nf, nbw, dur| Ph { sym, kind: Kind::Fricative, voiced: false, a: [0.0; 5], nf, nbw, na: 1.0, dur, ..NONE };
    let stop = |sym, voiced, nf, nbw| Ph { sym, kind: Kind::Plosive, voiced, f: [300.0, 1500.0, 2500.0, 3300.0, 3750.0], a: [0.4, 0.1, 0.05, 0.02, 0.01], nf, nbw, na: 1.0, dur: 0.06, ..NONE };
    Some(match c {
        'a' => vowel('a', 730.0, 1090.0, 2440.0),
        'e' => vowel('e', 530.0, 1840.0, 2480.0),
        'i' => vowel('i', 270.0, 2290.0, 3010.0),
        'o' => vowel('o', 570.0, 840.0, 2410.0),
        'u' => vowel('u', 300.0, 870.0, 2240.0),
        // The open e and o ("é", "ó").
        'E' => vowel('E', 610.0, 1900.0, 2540.0),
        'O' => vowel('O', 590.0, 880.0, 2540.0),
        'm' => Ph { sym: 'm', kind: Kind::Nasal, f: [250.0, 1100.0, 2200.0, 3300.0, 3750.0], a: [0.8, 0.08, 0.05, 0.02, 0.01], dur: 0.07, ..NONE },
        'n' => Ph { sym: 'n', kind: Kind::Nasal, f: [250.0, 1700.0, 2500.0, 3300.0, 3750.0], a: [0.8, 0.1, 0.06, 0.02, 0.01], dur: 0.07, ..NONE },
        'l' => Ph { sym: 'l', kind: Kind::Liquid, f: [360.0, 1300.0, 2700.0, 3300.0, 3750.0], a: [0.9, 0.35, 0.2, 0.1, 0.05], dur: 0.07, ..NONE },
        'r' => Ph { sym: 'r', kind: Kind::Liquid, f: [450.0, 1300.0, 1700.0, 3300.0, 3750.0], a: [0.8, 0.4, 0.3, 0.1, 0.05], dur: 0.04, ..NONE },
        's' => plain_noise('s', 7000.0, 3500.0, 0.1),
        'x' => plain_noise('x', 3800.0, 2400.0, 0.1),
        'f' => plain_noise('f', 6000.0, 5000.0, 0.09),
        'h' => plain_noise('h', 1800.0, 3000.0, 0.06),
        'z' => voiced_noise('z', 7000.0, 3500.0, 0.09),
        'j' => voiced_noise('j', 3800.0, 2400.0, 0.09),
        'v' => voiced_noise('v', 6000.0, 5000.0, 0.08),
        'p' => stop('p', false, 900.0, 1500.0),
        't' => stop('t', false, 4200.0, 3000.0),
        'k' => stop('k', false, 2000.0, 1800.0),
        'b' => stop('b', true, 900.0, 1500.0),
        'd' => stop('d', true, 4200.0, 3000.0),
        'g' => stop('g', true, 2000.0, 1800.0),
        _ => return None,
    })
}

/// The sound a written letter (or letters) stands for: accents and the usual spellings (c before e/i, "qu", "ch", "lh", "nh", "ç", "w", "y").
fn letters(word: &[char]) -> Vec<char> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < word.len() {
        let c = word[i];
        let next = word.get(i + 1).copied();
        let after = word.get(i + 2).copied();
        let front = |c: Option<char>| matches!(c, Some('e' | 'i' | 'é' | 'ê' | 'í' | 'y'));
        match (c, next) {
            ('c', Some('h')) => {
                out.push('x');
                i += 2;
                continue;
            }
            ('l', Some('h')) => {
                out.extend(['l', 'i']);
                i += 2;
                continue;
            }
            ('n', Some('h')) => {
                out.extend(['n', 'i']);
                i += 2;
                continue;
            }
            ('s', Some('s')) | ('r', Some('r')) => {
                out.push(if c == 's' { 's' } else { 'r' });
                i += 2;
                continue;
            }
            ('q' | 'g', Some('u')) if front(after) => {
                out.push(if c == 'q' { 'k' } else { 'g' });
                i += 2;
                continue;
            }
            _ => {}
        }
        let s = match c {
            'a' | 'á' | 'à' | 'â' | 'ã' => 'a',
            'e' | 'ê' => 'e',
            'é' => 'E',
            'i' | 'í' | 'y' => 'i',
            'o' | 'ô' | 'õ' => 'o',
            'ó' => 'O',
            'u' | 'ú' | 'w' => 'u',
            'ç' => 's',
            'c' => if front(next) { 's' } else { 'k' },
            'q' => 'k',
            'g' if front(next) => 'j',
            c if c.is_ascii_alphabetic() => c,
            _ => {
                i += 1;
                continue;
            }
        };
        out.push(s);
        i += 1;
    }
    out
}

/// A sung syllable: its sounds in order, and which of them is the vowel that lasts as long as the note.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Syllable {
    pub segs: [Ph; 8],
    pub n: usize,
    pub nucleus: usize,
}

impl Syllable {
    /// Reads one syllable of text (letters; `-`, spaces and punctuation are not part of it). Consonants before the first vowel come
    /// first; a later vowel is a short glide (a diphthong); consonants after the vowel close the syllable. `None` if there is nothing
    /// to sing.
    pub fn parse(text: &str) -> Option<Syllable> {
        let word: Vec<char> = text.to_lowercase().chars().collect();
        let ph: Vec<Ph> = letters(&word).into_iter().filter_map(phoneme).collect();
        if ph.is_empty() {
            return None;
        }
        let mut s = Syllable { segs: [NONE; 8], n: 0, nucleus: 0 };
        let nuc = ph.iter().position(|p| p.kind == Kind::Vowel);
        for (i, p) in ph.iter().enumerate() {
            if s.n >= 8 {
                break;
            }
            let mut p = *p;
            if p.kind == Kind::Vowel && Some(i) != nuc {
                p.dur = 0.07;
            }
            s.segs[s.n] = p;
            s.n += 1;
        }
        s.nucleus = nuc.map_or(s.n - 1, |n| n.min(s.n - 1));
        if nuc.is_none() {
            // Only consonants ("sh", "mm"): the last one is held.
            s.segs[s.nucleus].dur = 0.0;
        }
        Some(s)
    }

    /// The syllables of a lyric: words and parts split by spaces and hyphens, each part one note.
    pub fn lyric(text: &str) -> Vec<Syllable> {
        text.split(|c: char| c.is_whitespace() || c == '-' || c == '/').filter_map(Syllable::parse).collect()
    }
}

/// The voice: its numbers (`.evoice`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Voicing {
    /// The size of the vocal tract: formants move up (smaller) or down (larger), in semitones.
    pub shift: f32,
    /// How much of the sound is breath (0..1).
    pub breath: f32,
    /// Roughness: drive and a slow flutter (0..1).
    pub growl: f32,
    /// How bright the source is (0..1).
    pub bright: f32,
    /// How open the glottis is (0.4..0.95): lower is pressed and buzzy, higher is soft.
    pub open: f32,
    /// The vibrato: rate in Hz (used when `vib_div` is 0), depth in cents, and when it is not 0 a rate of that many cycles per beat.
    pub vib_rate: f32,
    pub vib_cents: f32,
    pub vib_div: f32,
    /// How fast the pitch slides to a new note (s).
    pub glide: f32,
    /// Scale of the first three formants (a voice's own shape, found by `extract`), and of all the bandwidths.
    pub tract: [f32; 3],
    pub bw_scale: f32,
    /// Speed of the consonants (1: normal).
    pub speed: f32,
    pub gain: f32,
}

impl Default for Voicing {
    fn default() -> Voicing {
        Voicing { shift: 0.0, breath: 0.1, growl: 0.0, bright: 0.5, open: 0.7, vib_rate: 5.2, vib_cents: 25.0, vib_div: 0.0, glide: 0.04, tract: [1.0; 3], bw_scale: 1.0, speed: 1.0, gain: 0.8 }
    }
}

pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub min: f32,
    pub max: f32,
}

pub const FIELDS: [Field; 9] = [
    Field { key: "shift", label: "Formant", min: -12.0, max: 12.0 },
    Field { key: "breath", label: "Breath", min: 0.0, max: 1.0 },
    Field { key: "growl", label: "Growl", min: 0.0, max: 1.0 },
    Field { key: "bright", label: "Bright", min: 0.0, max: 1.0 },
    Field { key: "open", label: "Open", min: 0.4, max: 0.95 },
    Field { key: "vib_rate", label: "Vib rate", min: 0.0, max: 9.0 },
    Field { key: "vib_cents", label: "Vib depth", min: 0.0, max: 100.0 },
    Field { key: "glide", label: "Glide", min: 0.0, max: 0.4 },
    Field { key: "gain", label: "Gain", min: 0.0, max: 1.5 },
];

impl Voicing {
    pub fn get(&self, i: usize) -> f32 {
        [self.shift, self.breath, self.growl, self.bright, self.open, self.vib_rate, self.vib_cents, self.glide, self.gain][i]
    }

    pub fn set(&mut self, i: usize, v: f32) {
        let v = v.clamp(FIELDS[i].min, FIELDS[i].max);
        match i {
            0 => self.shift = v,
            1 => self.breath = v,
            2 => self.growl = v,
            3 => self.bright = v,
            4 => self.open = v,
            5 => self.vib_rate = v,
            6 => self.vib_cents = v,
            7 => self.glide = v,
            _ => self.gain = v,
        }
    }

    pub fn clamp(&mut self) {
        for i in 0..FIELDS.len() {
            let v = self.get(i);
            self.set(i, if v.is_finite() { v } else { FIELDS[i].min });
        }
        self.vib_div = if self.vib_div.is_finite() { self.vib_div.clamp(0.0, 8.0) } else { 0.0 };
        for t in &mut self.tract {
            *t = if t.is_finite() { t.clamp(0.6, 1.6) } else { 1.0 };
        }
        self.bw_scale = if self.bw_scale.is_finite() { self.bw_scale.clamp(0.5, 2.0) } else { 1.0 };
        self.speed = if self.speed.is_finite() { self.speed.clamp(0.5, 2.0) } else { 1.0 };
    }

    /// The vibrato's rate (Hz) at `bpm`.
    pub fn vibrato_hz(&self, bpm: f32) -> f32 {
        if self.vib_div > 0.0 { bpm / 60.0 * self.vib_div } else { self.vib_rate }
    }
}

/// A voice profile (`.evoice`).
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    pub v: Voicing,
}

impl Profile {
    pub fn new(name: &str) -> Profile {
        Profile { name: name.into(), v: Voicing::default() }
    }

    pub fn to_text(&self) -> String {
        let v = &self.v;
        let mut t = format!("# Eros Voice profile (.evoice)\nformat = 1\nname = {}\n", self.name);
        for (i, f) in FIELDS.iter().enumerate() {
            t += &format!("{} = {}\n", f.key, v.get(i));
        }
        t += &format!("vib_div = {}\ntract = {} {} {}\nbw_scale = {}\nspeed = {}\n", v.vib_div, v.tract[0], v.tract[1], v.tract[2], v.bw_scale, v.speed);
        t
    }

    /// Reads `.evoice` text; the second value counts lines that were not understood.
    pub fn from_text(text: &str) -> (Profile, usize) {
        let mut p = Profile::new("Voice");
        let mut skipped = 0;
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let ok = l.split_once('=').is_some_and(|(k, v)| {
                let (k, v) = (k.trim(), v.trim());
                let num = |s: &str| s.parse::<f32>().ok();
                match k {
                    "format" => true,
                    "name" => {
                        p.name = v.into();
                        true
                    }
                    "vib_div" => num(v).map(|x| p.v.vib_div = x).is_some(),
                    "bw_scale" => num(v).map(|x| p.v.bw_scale = x).is_some(),
                    "speed" => num(v).map(|x| p.v.speed = x).is_some(),
                    "tract" => {
                        let t: Vec<f32> = v.split_whitespace().filter_map(num).collect();
                        t.len() == 3 && {
                            p.v.tract = [t[0], t[1], t[2]];
                            true
                        }
                    }
                    _ => FIELDS.iter().position(|f| f.key == k).is_some_and(|i| num(v).map(|x| p.v.set(i, x)).is_some()),
                }
            });
            if !ok {
                skipped += 1;
            }
        }
        p.v.clamp();
        (p, skipped)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The singer

/// A cheap noise (xorshift).
#[derive(Clone, Copy)]
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// One voice singing one syllable at a time.
#[derive(Clone, Copy)]
pub struct Singer {
    rate: f32,
    voicing: Voicing,
    bpm: f32,
    syl: Syllable,
    on: bool,
    held: bool,
    seg: usize,
    seg_t: f32,
    release_t: f32,
    note_t: f32,
    // the pitch (Hz): where it is and where it goes
    f0: f32,
    target: f32,
    phase: f32,
    vib_phase: f32,
    // smoothed targets
    f: [f32; 5],
    bw: [f32; 5],
    a: [f32; 5],
    nf: f32,
    nbw: f32,
    na: f32,
    voiced: f32,
    amp: f32,
    vel: f32,
    svf: [Svf; 5],
    nsvf: Svf,
    tilt: f32,
    noise: Noise,
    growl_phase: f32,
    burst: f32,
    peak: f32,
}

impl Singer {
    pub fn new(rate: f32) -> Singer {
        let ph = phoneme('a').unwrap_or(NONE);
        Singer {
            rate: rate.max(8000.0),
            voicing: Voicing::default(),
            bpm: 120.0,
            syl: Syllable { segs: [ph; 8], n: 1, nucleus: 0 },
            on: false,
            held: false,
            seg: 0,
            seg_t: 0.0,
            release_t: 0.0,
            note_t: 0.0,
            f0: 220.0,
            target: 220.0,
            phase: 0.0,
            vib_phase: 0.0,
            f: ph.f,
            bw: ph.bw,
            a: ph.a,
            nf: 3000.0,
            nbw: 2000.0,
            na: 0.0,
            voiced: 0.0,
            amp: 0.0,
            vel: 1.0,
            svf: [Svf::default(); 5],
            nsvf: Svf::default(),
            tilt: 0.0,
            noise: Noise(0x1234_5678),
            growl_phase: 0.0,
            burst: 0.0,
            peak: 0.0,
        }
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.max(8000.0);
    }

    pub fn set_voicing(&mut self, v: &Voicing) {
        self.voicing = *v;
    }

    pub fn set_tempo(&mut self, bpm: f32) {
        self.bpm = bpm.clamp(20.0, 400.0);
    }

    pub fn active(&self) -> bool {
        self.on
    }

    /// The note it is singing (Hz it is gliding to), while it sings.
    pub fn pitch(&self) -> f32 {
        self.target
    }

    /// Starts a syllable at `hz`. If a note is still sounding, the voice slides to the new pitch instead of restarting its pitch.
    pub fn note_on(&mut self, syl: &Syllable, hz: f32, vel: f32) {
        let legato = self.on && self.amp > 0.05;
        self.syl = *syl;
        self.target = hz.clamp(30.0, 2000.0);
        if !legato {
            self.f0 = self.target;
            self.vib_phase = 0.0;
            self.note_t = 0.0;
            self.phase = 0.0;
        }
        self.vel = vel.clamp(0.0, 1.0);
        self.on = true;
        self.held = true;
        self.seg = 0;
        self.seg_t = 0.0;
        self.release_t = 0.0;
        self.burst = 0.0;
    }

    pub fn note_off(&mut self) {
        self.held = false;
    }

    pub fn all_off(&mut self) {
        self.on = false;
        self.held = false;
        self.amp = 0.0;
    }

    fn glottal(p: f32, open: f32) -> f32 {
        // Rosenberg's pulse, as the flow's derivative: a smooth opening and a quick close.
        let (tp, tn) = (0.6 * open, 0.4 * open);
        if p < tp {
            (PI * p / tp).sin() * 0.5 * PI / tp / 4.0
        } else if p < tp + tn {
            -(0.5 * PI * (p - tp) / tn).sin()
        } else {
            0.0
        }
    }

    /// One sample of the voice.
    pub fn tick(&mut self) -> f32 {
        let v = self.voicing;
        let dt = 1.0 / self.rate;
        if !self.on {
            return 0.0;
        }
        // Which sound of the syllable we are in, and how long it lasts.
        let speed = v.speed;
        let cur = self.syl.segs[self.seg.min(self.syl.n - 1)];
        let is_nucleus = self.seg == self.syl.nucleus;
        self.seg_t += dt;
        if is_nucleus {
            if !self.held {
                self.seg += 1;
                self.seg_t = 0.0;
                if self.seg >= self.syl.n {
                    self.release_t += dt;
                }
            }
        } else if self.seg < self.syl.n && self.seg_t >= cur.dur / speed {
            self.seg += 1;
            self.seg_t = 0.0;
        }
        let in_tail = self.seg >= self.syl.n;
        if in_tail {
            self.release_t += dt;
            if self.release_t > 0.06 && self.amp < 0.002 {
                self.on = false;
            }
        }
        let ph = self.syl.segs[self.seg.min(self.syl.n - 1)];
        // Targets for this sound.
        let closure = ph.kind == Kind::Plosive && self.seg_t < 0.03 / speed;
        let voiced_t = match ph.kind {
            Kind::Vowel | Kind::Nasal | Kind::Liquid => 1.0,
            Kind::Fricative => if ph.voiced { 0.7 } else { 0.0 },
            Kind::Plosive => if ph.voiced { 0.25 } else { 0.0 },
        };
        let amp_t = if in_tail { 0.0 } else if closure { if ph.voiced { 0.25 } else { 0.0 } } else { 1.0 };
        let shift = (v.shift / 12.0).exp2();
        let tract = [v.tract[0], v.tract[1], v.tract[2], 1.0, 1.0];
        let c = 1.0 - (-dt / (0.012 / speed)).exp();
        let ca = 1.0 - (-dt / 0.006).exp();
        for i in 0..5 {
            let ft = (ph.f[i] * shift * tract[i]).min(self.rate * 0.45);
            self.f[i] += (ft - self.f[i]) * c;
            self.bw[i] += (ph.bw[i] * v.bw_scale * (1.0 + v.breath * 0.6) - self.bw[i]) * c;
            self.a[i] += (ph.a[i] - self.a[i]) * c;
        }
        let (nf_t, nbw_t, na_t) = match ph.kind {
            Kind::Fricative => (ph.nf * shift, ph.nbw, ph.na),
            Kind::Plosive if !closure => {
                // a burst that dies in about 15 ms, then (voiceless) aspiration
                let burst = (-(self.seg_t - 0.03 / speed).max(0.0) / 0.012).exp();
                (ph.nf * shift, ph.nbw, ph.na * if ph.voiced { burst * 0.7 } else { burst + 0.1 })
            }
            _ => (self.nf, self.nbw, 0.0),
        };
        self.nf += (nf_t - self.nf) * c * 2.0;
        self.nbw += (nbw_t - self.nbw) * c * 2.0;
        self.na += (na_t - self.na) * ca * 2.0;
        self.voiced += (voiced_t - self.voiced) * ca;
        let attack = if self.seg == 0 && self.syl.nucleus == 0 { 0.012 } else { 0.004 };
        let release = if in_tail { 0.05 } else { 0.006 };
        self.amp += (amp_t - self.amp) * (1.0 - (-dt / if amp_t > self.amp { attack } else { release }).exp());
        // The pitch: slide, then vibrato (it fades in after the note starts).
        self.f0 += (self.target - self.f0) * (1.0 - (-dt / v.glide.max(0.001)).exp());
        self.note_t += dt;
        self.vib_phase = (self.vib_phase + v.vibrato_hz(self.bpm) * dt).fract();
        let vib = (self.vib_phase * TAU).sin() * v.vib_cents / 1200.0 * (self.note_t / 0.3).min(1.0);
        let f0 = self.f0 * vib.exp2();
        self.phase = (self.phase + f0 * dt).fract();
        // The source: the glottal pulse and breath.
        let open = (v.open + v.breath * 0.2).min(0.95);
        let pulse = Self::glottal(self.phase, open) * self.voiced;
        let openness = 0.4 + 0.6 * (self.phase / (0.6 * open)).min(1.0);
        let breath = self.noise.next() * v.breath * 0.35 * openness * self.voiced.max(0.4);
        let src = pulse + breath;
        // The five formants in parallel.
        let mut out = 0.0;
        for i in 0..5 {
            let g = (PI * self.f[i] / self.rate).tan();
            let k = (self.bw[i] / self.f[i].max(50.0)).clamp(0.02, 2.0);
            out += self.svf[i].run(src, g, k).bp * k * self.a[i] * 2.2;
        }
        // Frication.
        let g = (PI * self.nf.clamp(200.0, self.rate * 0.45) / self.rate).tan();
        let k = (self.nbw / self.nf.max(200.0)).clamp(0.05, 2.0);
        let n = self.noise.next();
        out += self.nsvf.run(n, g, k).bp * k * self.na * 1.4;
        // The colour of the source: a low-pass whose cutoff is the brightness.
        let cut = 1200.0 + v.bright * 9000.0;
        let a = 1.0 - (-TAU * cut / self.rate).exp();
        self.tilt += (out - self.tilt) * a;
        let mut y = self.tilt;
        if v.growl > 0.0 {
            y = (y * (1.0 + 5.0 * v.growl)).tanh() / (1.0 + 1.5 * v.growl);
            self.growl_phase = (self.growl_phase + 62.0 * dt).fract();
            y *= 1.0 - v.growl * 0.45 * (0.5 + 0.5 * (self.growl_phase * TAU).sin());
        }
        let y = y * self.amp * self.vel * v.gain * 0.5;
        self.peak = self.peak.max(y.abs());
        y
    }
}

/// A note of a phrase for [`render_phrase`]: the syllable, the MIDI note, when it starts and how long it is held (s).
pub struct PhraseNote<'a> {
    pub text: &'a str,
    pub note: u8,
    pub start: f32,
    pub len: f32,
}

pub fn hz_of(note: u8) -> f32 {
    440.0 * ((note as f32 - 69.0) / 12.0).exp2()
}

/// A phrase sung by one voice, as a mono signal (what the Sample tab plays and what tests listen to).
pub fn render_phrase(v: &Voicing, notes: &[PhraseNote], rate: f32, bpm: f32) -> Vec<f32> {
    let mut s = Singer::new(rate);
    s.set_voicing(v);
    s.set_tempo(bpm);
    let end = notes.iter().map(|n| n.start + n.len).fold(0.0, f32::max) + 0.4;
    let frames = (end * rate) as usize;
    let mut out = vec![0.0; frames];
    let mut order: Vec<&PhraseNote> = notes.iter().collect();
    order.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut next = 0;
    let mut off_at: Option<usize> = None;
    for (i, o) in out.iter_mut().enumerate() {
        while next < order.len() && (order[next].start * rate) as usize <= i {
            if let Some(syl) = Syllable::parse(order[next].text) {
                s.note_on(&syl, hz_of(order[next].note), 0.9);
                off_at = Some(((order[next].start + order[next].len) * rate) as usize);
            }
            next += 1;
        }
        if off_at == Some(i) {
            s.note_off();
        }
        *o = s.tick();
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Voice -> profile

const LOW: f32 = 90.0;

/// The formants (up to three) of a frame by linear prediction: the peaks of the model's spectrum. The frame is first brought down to
/// about 11 kHz (averaging neighbours), so a model of 12 poles spans the speech band and does not follow the pitch's harmonics.
fn formants_of(frame: &[f32], rate: f32) -> Vec<f32> {
    let d = ((rate / 11000.0) as usize).max(1);
    let frame: Vec<f32> = frame.chunks_exact(d).map(|c| c.iter().sum::<f32>() / d as f32).collect();
    let rate = rate / d as f32;
    // Pre-emphasis and a window.
    let n = frame.len();
    let x: Vec<f64> = (0..n).map(|i| {
        let e = if i > 0 { f64::from(frame[i]) - 0.97 * f64::from(frame[i - 1]) } else { f64::from(frame[i]) };
        e * (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos())
    }).collect();
    let order = (2 + (rate / 1000.0) as usize).clamp(8, 14);
    let r: Vec<f64> = (0..=order).map(|k| (k..n).map(|i| x[i] * x[i - k]).sum()).collect();
    if r[0] < 1e-9 {
        return Vec::new();
    }
    // Levinson-Durbin.
    let mut a = vec![0.0f64; order + 1];
    a[0] = 1.0;
    let mut err = r[0];
    for i in 1..=order {
        let acc: f64 = (0..i).map(|j| a[j] * r[i - j]).sum();
        let k = -acc / err;
        let prev = a.clone();
        for j in 1..i {
            a[j] = prev[j] + k * prev[i - j];
        }
        a[i] = k;
        err *= 1.0 - k * k;
        if err <= 0.0 {
            break;
        }
    }
    // The model's spectrum from 150 Hz to 4.5 kHz, and its peaks.
    let top = 4500.0f32.min(rate * 0.45);
    let steps = 450;
    let spec: Vec<f64> = (0..steps)
        .map(|s| {
            let w = std::f64::consts::TAU * f64::from(LOW + (top - LOW) * s as f32 / steps as f32) / f64::from(rate);
            let (mut re, mut im) = (0.0, 0.0);
            for (j, c) in a.iter().enumerate() {
                re += c * (w * j as f64).cos();
                im -= c * (w * j as f64).sin();
            }
            1.0 / (re * re + im * im).max(1e-12)
        })
        .collect();
    let mut peaks = Vec::new();
    for s in 1..steps - 1 {
        if spec[s] > spec[s - 1] && spec[s] >= spec[s + 1] {
            peaks.push(LOW + (top - LOW) * s as f32 / steps as f32);
        }
    }
    peaks
}

/// Sets a voice to match a recording of someone speaking or singing: the size of the vocal tract (formant shift) and the shape of its
/// three main formants from the voiced parts, the breathiness from how noisy they are, and the brightness from the spectral tilt.
/// The audio is not kept. The result is a profile named `name`.
pub fn extract(left: &[f32], right: &[f32], rate: u32, name: &str) -> Profile {
    let n = left.len().min(right.len());
    let x: Vec<f32> = (0..n).map(|i| 0.5 * (left[i] + right[i])).collect();
    let rate_f = rate as f32;
    let frame = (rate_f * 0.046) as usize;
    let mut p = Profile::new(name);
    if n < frame * 2 {
        return p;
    }
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    let mut formant_rows: Vec<[f32; 3]> = Vec::new();
    let (mut noisy, mut counted, mut hf, mut total_e) = (0.0f32, 0, 0.0f64, 0.0f64);
    let mut at = 0;
    while at + frame <= n {
        let seg = &x[at..at + frame];
        at += frame / 2;
        let rms = (seg.iter().map(|v| v * v).sum::<f32>() / frame as f32).sqrt();
        if rms < peak * 0.05 {
            continue;
        }
        // Only voiced frames: they have a clear period.
        let Some(f0) = crate::pitch::yin(seg, rate) else { continue };
        if !(60.0..700.0).contains(&f0) {
            continue;
        }
        let fm = formants_of(seg, rate_f);
        if fm.len() < 3 {
            continue;
        }
        formant_rows.push([fm[0], fm[1], fm[2]]);
        // Its noisiness: how far the pitch period is from repeating exactly.
        let lag = (rate_f / f0 as f32).round() as usize;
        if lag * 2 < frame {
            let (mut d, mut e) = (0.0f32, 0.0f32);
            for i in 0..frame - lag {
                d += (seg[i] - seg[i + lag]).powi(2);
                e += seg[i] * seg[i] + seg[i + lag] * seg[i + lag];
            }
            noisy += (d / e.max(1e-9)).min(1.0);
            counted += 1;
        }
        let diff: f64 = seg.windows(2).map(|w| f64::from(w[1] - w[0]).powi(2)).sum();
        hf += diff;
        total_e += seg.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
    }
    if formant_rows.is_empty() {
        return p;
    }
    // Each frame is matched to the vowel it is closest to, up to one scale for all its formants; that scale is the size of this
    // voice's tract, so a mix of vowels does not bias it.
    let refs: Vec<[f32; 3]> = ['a', 'e', 'i', 'o', 'u', 'E', 'O'].iter().filter_map(|c| phoneme(*c)).map(|p| [p.f[0], p.f[1], p.f[2]]).collect();
    let mut scales = Vec::new();
    let mut shapes: Vec<[f32; 3]> = Vec::new();
    for row in &formant_rows {
        let best = refs
            .iter()
            .map(|r| {
                let l: [f32; 3] = std::array::from_fn(|i| (row[i] / r[i]).ln());
                let m = (l[0] + l[1] + l[2]) / 3.0;
                let cost = l.iter().map(|x| (x - m).powi(2)).sum::<f32>();
                (cost, m, l)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((cost, m, l)) = best
            && cost < 0.05
        {
            scales.push(m);
            shapes.push(std::array::from_fn(|i| (l[i] - m).exp()));
        }
    }
    if scales.is_empty() {
        return p;
    }
    let median = |mut v: Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    p.v.shift = (12.0 * median(scales).exp().log2()).clamp(-12.0, 12.0);
    p.v.tract = std::array::from_fn(|i| median(shapes.iter().map(|r| r[i]).collect()).clamp(0.8, 1.25));
    let nz = if counted > 0 { noisy / counted as f32 } else { 0.0 };
    // (calibrated on the engine's own voice: a clean one reads about 0.025, a fully breathy one about 0.06)
    p.v.breath = ((nz - 0.02) * 14.0).clamp(0.0, 0.8);
    let tilt = (hf / total_e.max(1e-12)) as f32; // 0 (dark) .. 4 (all high frequency)
    p.v.bright = (tilt * 1.2).clamp(0.1, 0.95);
    p.v.clamp();
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::fft;

    const RATE: f32 = 44100.0;

    fn sing(text: &str, note: u8, secs: f32, v: &Voicing) -> Vec<f32> {
        render_phrase(v, &[PhraseNote { text, note, start: 0.05, len: secs }], RATE, 120.0)
    }

    /// Energy in [lo, hi) Hz of the middle of a signal, and the spectral centroid.
    fn spectrum(x: &[f32], lo: f32, hi: f32) -> (f64, f64) {
        let size = 8192;
        let start = (x.len() / 2).saturating_sub(size / 2);
        let (mut re, mut im) = (vec![0.0f64; size], vec![0.0f64; size]);
        for i in 0..size.min(x.len() - start) {
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / size as f64).cos();
            re[i] = f64::from(x[start + i]) * w;
        }
        fft(&mut re, &mut im);
        let bin = f64::from(RATE) / size as f64;
        let p: Vec<f64> = (0..size / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect();
        let band: f64 = p.iter().enumerate().filter(|(k, _)| (*k as f64 * bin) >= f64::from(lo) && (*k as f64 * bin) < f64::from(hi)).map(|(_, v)| v).sum();
        let total: f64 = p.iter().sum::<f64>().max(1e-20);
        let centroid = p.iter().enumerate().map(|(k, v)| k as f64 * bin * v).sum::<f64>() / total;
        (band / total, centroid)
    }

    #[test]
    fn syllables_are_read_from_spelling() {
        let s = |t: &str| {
            let y = Syllable::parse(t).unwrap();
            (y.segs[..y.n].iter().map(|p| p.sym).collect::<String>(), y.nucleus)
        };
        assert_eq!(s("la"), ("la".into(), 1));
        assert_eq!(s("pra"), ("pra".into(), 2));
        assert_eq!(s("chá"), ("xa".into(), 1));
        assert_eq!(s("ção"), ("sao".into(), 1));
        assert_eq!(s("que"), ("ke".into(), 1));
        assert_eq!(s("gi"), ("ji".into(), 1));
        assert_eq!(s("mar"), ("mar".into(), 1));
        assert_eq!(s("a"), ("a".into(), 0));
        assert!(Syllable::parse("1 ?").is_none());
        assert_eq!(Syllable::lyric("la-la-lá mi ra").len(), 5);
    }

    #[test]
    fn a_vowel_sings_the_note_with_its_formants() {
        let v = Voicing { vib_cents: 0.0, breath: 0.0, ..Voicing::default() };
        for (note, want) in [(69u8, 440.0f64), (57, 220.0), (45, 110.0)] {
            let x = sing("a", note, 1.0, &v);
            let mid = x.len() / 2;
            let f = crate::pitch::yin(&x[mid..mid + 4096], RATE as u32).unwrap();
            assert!((f / want - 1.0).abs() < 0.03, "note {note}: {f} Hz");
        }
        // "u" has its second formant near 900 Hz, "i" has none there.
        let i = spectrum(&sing("i", 57, 1.0, &v), 700.0, 1100.0).0;
        let u = spectrum(&sing("u", 57, 1.0, &v), 700.0, 1100.0).0;
        assert!(u > 2.0 * i, "energy at 0.7-1.1 kHz (the second formant of u): u {u}, i {i}");
        // "a" has its energy where its first formant is: more at 600-1000 Hz than "i" has.
        assert!(spectrum(&sing("a", 57, 1.0, &v), 600.0, 1000.0).0 > 2.0 * spectrum(&sing("i", 57, 1.0, &v), 600.0, 1000.0).0);
    }

    #[test]
    fn consonants_have_their_own_sounds() {
        let v = Voicing { vib_cents: 0.0, ..Voicing::default() };
        let hi = |t: &str| {
            let x = sing(t, 57, 0.6, &v);
            let head = &x[(0.05 * RATE) as usize..(0.17 * RATE) as usize];
            let diff: f32 = head.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
            let all: f32 = head.iter().map(|v| v * v).sum::<f32>().max(1e-9);
            diff / all
        };
        assert!(hi("sa") > 3.0 * hi("ma"), "s is noisy and high, m is low");
        // A "p" is closed before it bursts: the first 20 ms are nearly silent next to the vowel.
        let x = sing("pa", 57, 0.6, &v);
        let rms = |a: f32, b: f32| (x[(a * RATE) as usize..(b * RATE) as usize].iter().map(|v| v * v).sum::<f32>() / ((b - a) * RATE)).sqrt();
        assert!(rms(0.05, 0.07) < 0.3 * rms(0.3, 0.4), "closure {} vs vowel {}", rms(0.05, 0.07), rms(0.3, 0.4));
        assert!(rms(0.3, 0.4) > 0.02);
        // A sung syllable ends: the voice goes quiet and stops.
        let x = sing("la", 57, 0.3, &v);
        assert!(x[x.len() - 2000..].iter().all(|s| s.abs() < 0.01));
        assert!(x.iter().all(|s| s.is_finite() && s.abs() < 1.5));
    }

    #[test]
    fn breath_growl_and_formant_shift_change_the_voice_and_vibrato_follows_the_tempo() {
        let base = Voicing { vib_cents: 0.0, breath: 0.0, ..Voicing::default() };
        let hf = |v: &Voicing| spectrum(&sing("a", 57, 1.0, v), 4000.0, 12000.0).0;
        assert!(hf(&Voicing { breath: 0.8, ..base }) > 3.0 * hf(&base), "breath adds noise up high");
        assert!(hf(&Voicing { growl: 1.0, ..base }) > hf(&base), "growl adds harmonics");
        let up = spectrum(&sing("a", 57, 1.0, &Voicing { shift: 6.0, ..base }), 1500.0, 4000.0).0;
        let down = spectrum(&sing("a", 57, 1.0, &Voicing { shift: -6.0, ..base }), 1500.0, 4000.0).0;
        assert!(up > 1.5 * down, "a smaller tract has more up high ({up} vs {down})");
        let v = Voicing { vib_div: 2.0, ..base };
        assert_eq!((v.vibrato_hz(120.0), v.vibrato_hz(60.0)), (4.0, 2.0));
        assert_eq!(Voicing::default().vibrato_hz(60.0), 5.2);
        // Vibrato moves the pitch.
        let x = sing("a", 57, 1.5, &Voicing { vib_cents: 80.0, vib_rate: 5.0, breath: 0.0, ..Voicing::default() });
        let pitch_at = |t: f32| crate::pitch::yin(&x[(t * RATE) as usize..(t * RATE) as usize + 2048], RATE as u32).unwrap();
        let ps: Vec<f64> = (0..8).map(|i| pitch_at(0.6 + i as f32 * 0.025)).collect();
        let (lo, hi) = (ps.iter().cloned().fold(f64::MAX, f64::min), ps.iter().cloned().fold(0.0, f64::max));
        assert!(hi / lo > 1.02, "the pitch does not move: {ps:?}");
    }

    #[test]
    fn profiles_round_trip_as_text() {
        let mut p = Profile::new("Alto");
        p.v.shift = 3.5;
        p.v.breath = 0.3;
        p.v.vib_div = 1.0;
        p.v.tract = [1.05, 0.95, 1.1];
        let (back, skipped) = Profile::from_text(&p.to_text());
        assert_eq!((skipped, &back), (0, &p));
        let (q, s) = Profile::from_text("shift = 99\nwhat = 1\nname = x\ntract = 1 2\n");
        assert_eq!((q.v.shift, s), (12.0, 2));
    }

    #[test]
    fn a_recording_of_a_voice_gives_back_its_formant_shift_and_breathiness() {
        let notes: Vec<(&str, u8)> = vec![("la", 57), ("mi", 59), ("ba", 57), ("nu", 55), ("ro", 57), ("se", 59)];
        let make = |v: &Voicing| {
            let phrase: Vec<PhraseNote> = notes.iter().enumerate().map(|(i, (t, n))| PhraseNote { text: t, note: *n, start: 0.05 + i as f32 * 0.5, len: 0.45 }).collect();
            render_phrase(v, &phrase, RATE, 120.0)
        };
        let plain = Voicing { vib_cents: 5.0, breath: 0.0, ..Voicing::default() };
        let neutral = make(&plain);
        let a = extract(&neutral, &neutral, RATE as u32, "neutral");
        let small = make(&Voicing { shift: 4.0, ..plain });
        let b = extract(&small, &small, RATE as u32, "small");
        let large = make(&Voicing { shift: -4.0, ..plain });
        let c = extract(&large, &large, RATE as u32, "large");
        assert!(b.v.shift > a.v.shift + 3.0 && a.v.shift > c.v.shift + 3.0, "shifts {} {} {}", b.v.shift, a.v.shift, c.v.shift);
        let airy = make(&Voicing { breath: 0.9, ..plain });
        let d = extract(&airy, &airy, RATE as u32, "airy");
        assert!(d.v.breath > a.v.breath + 0.1, "breath {} vs {}", d.v.breath, a.v.breath);
        assert_eq!(a.name, "neutral");
        assert!(a.v.shift.abs() < 2.5, "the neutral voice reads as {} st", a.v.shift);
        // Silence and tiny clips give the default voice.
        assert_eq!(extract(&[0.0; 100], &[0.0; 100], 44100, "s").v, Voicing::default());
    }
}
