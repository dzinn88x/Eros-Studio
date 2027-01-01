// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Craft's generator: from a genre, an emotion, a number of bars, a harmonic complexity and a tonic it writes an
//! original idea in four layers (chords, melody, bass and drums), all as notes in a common time unit ([`TPB`] ticks to
//! the beat) that the app turns into the pattern's own ticks. Nothing here is taken from a recording: the chords are
//! stacked from the scale's own degrees, the progressions are the common ones of each family of scales, the melody
//! walks the scale around the chord tones, and the drum and bass grids are the usual ones of each genre. The same
//! settings and seed always give the same idea; a layer can be written again with another seed while the others stay
//! (the chords first: the melody and bass follow them, so they are written again after new chords). Written for
//! Eros Studio.

/// Ticks in a beat. A sixteenth is [`STEP`], a 4/4 bar is [`BAR`].
pub const TPB: u32 = 96;
pub const STEP: u32 = TPB / 4;
pub const BAR: u32 = TPB * 4;

/// The keys of the default Eros kit's pads (`os_dsp::drumsynth::DrumKit::factory`, pad 1 on key 36).
pub mod drum {
    pub const KICK: u8 = 36;
    pub const SNARE: u8 = 38;
    pub const CLAP: u8 = 39;
    pub const HAT: u8 = 40;
    pub const OPEN_HAT: u8 = 41;
    pub const CYMBAL: u8 = 42;
    pub const TOM: u8 = 43;
    pub const TOM_LOW: u8 = 44;
    pub const PERC: u8 = 46;
}

/// A small, fast generator of numbers (xorshift64*), so that a seed gives the same idea everywhere.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut r = Rng(seed ^ 0x9E37_79B9_7F4A_7C15);
        for _ in 0..4 {
            r.next();
        }
        r
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        if x == 0 {
            x = 0x2545_F491_4F6C_DD1D;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// 0..n (n >= 1).
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 33) % n.max(1) as u64) as usize
    }

    /// True with probability `p`.
    pub fn chance(&mut self, p: f32) -> bool {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32 <= p
    }

    pub fn range(&mut self, a: i32, b: i32) -> i32 {
        a + self.below((b - a + 1).max(1) as usize) as i32
    }

    pub fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

macro_rules! named_enum {
    ($(#[$m:meta])* $name:ident { $($v:ident => $s:expr),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($v),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            pub fn name(self) -> &'static str {
                match self { $($name::$v => $s),+ }
            }
        }
    };
}

named_enum!(Genre {
    TrapDrill => "Trap / Drill",
    AmapianoAfro => "Amapiano / Afrobeat",
    PopRnb => "Pop / R&B",
    HouseEdm => "House / EDM",
    LofiChill => "Lo-Fi / Chill",
    ReggaetonDancehall => "Reggaeton / Dancehall",
    RockSynthwave => "Rock / Synthwave",
    JazzNeoSoul => "Jazz / Neo-Soul",
});

named_enum!(Emotion {
    Dark => "Dark",
    Sad => "Sad",
    Uplifting => "Uplifting",
    Dreamy => "Chill / Dreamy",
    Hard => "Hard",
    Soulful => "Soulful",
});

named_enum!(Scale {
    Major => "Major",
    Minor => "Minor",
    Dorian => "Dorian",
    Phrygian => "Phrygian",
    Lydian => "Lydian",
    Mixolydian => "Mixolydian",
    HarmonicMinor => "Harmonic minor",
});

impl Scale {
    pub fn intervals(self) -> [u8; 7] {
        match self {
            Scale::Major => [0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => [0, 2, 3, 5, 7, 8, 10],
            Scale::Dorian => [0, 2, 3, 5, 7, 9, 10],
            Scale::Phrygian => [0, 1, 3, 5, 7, 8, 10],
            Scale::Lydian => [0, 2, 4, 6, 7, 9, 11],
            Scale::Mixolydian => [0, 2, 4, 5, 7, 9, 10],
            Scale::HarmonicMinor => [0, 2, 3, 5, 7, 8, 11],
        }
    }

    /// Whether its tonic chord is minor (its third is 3 semitones up).
    pub fn minor(self) -> bool {
        self.intervals()[2] == 3
    }
}

/// How rich the chords are: triads, sevenths, ninths, or jazz voicings (ninths, thirteenths, a dominant turnaround).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Complexity {
    Triads,
    Sevenths,
    Ninths,
    Jazz,
}

impl Complexity {
    pub const ALL: [Complexity; 4] = [Complexity::Triads, Complexity::Sevenths, Complexity::Ninths, Complexity::Jazz];

    pub fn name(self) -> &'static str {
        ["Triads", "Sevenths", "Ninths", "Jazz"][self as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Chords,
    Melody,
    Bass,
    Drums,
}

impl Layer {
    pub const ALL: [Layer; 4] = [Layer::Chords, Layer::Melody, Layer::Bass, Layer::Drums];

    pub fn name(self) -> &'static str {
        ["Chords", "Melody", "Bass", "Drums"][self as usize]
    }
}

/// What kind of bass sound the line is written for (Eros Bass's engines).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BassKind {
    Eight08,
    LogDrum,
    Sub,
    Synth,
    Pluck,
}

impl BassKind {
    pub fn name(self) -> &'static str {
        ["808", "Log Drum", "Sub Bass", "Bass Synth", "Pluck Bass"][self as usize]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub genre: Genre,
    pub emotion: Emotion,
    /// 4, 8 or 16.
    pub bars: u8,
    pub complexity: Complexity,
    /// 0 = C .. 11 = B.
    pub tonic: u8,
    /// `None`: the emotion and the genre pick one.
    pub scale: Option<Scale>,
    /// `None`: the genre's usual tempo.
    pub bpm: Option<f32>,
    pub seed: u64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { genre: Genre::TrapDrill, emotion: Emotion::Dark, bars: 8, complexity: Complexity::Sevenths, tonic: 9, scale: None, bpm: None, seed: 1 }
    }
}

/// A note: ticks from the start of the idea (of [`TPB`] to the beat), a MIDI key (60 = middle C) and a velocity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note {
    pub start: u32,
    pub len: u32,
    pub key: u8,
    pub vel: u8,
}

/// One chord of the progression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub start_bar: u8,
    pub bars: u8,
    /// The root's pitch class.
    pub root: u8,
    /// "Am7".
    pub name: String,
    /// "i7".
    pub roman: String,
    /// The notes as voiced (lowest first).
    pub notes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Idea {
    pub settings: Settings,
    pub scale: Scale,
    pub bpm: f32,
    pub bass_kind: BassKind,
    pub chords: Vec<Chord>,
    layers: [Vec<Note>; 4],
}

const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

pub fn note_name(pc: u8) -> &'static str {
    NAMES[usize::from(pc % 12)]
}

/// The key of scale degree `x` (0 = the tonic, 7 = an octave up, -1 = the seventh below).
fn scale_key(scale: Scale, tonic: u8, x: i32) -> i32 {
    let base = 60 + i32::from(tonic) - if tonic >= 6 { 12 } else { 0 };
    base + i32::from(scale.intervals()[x.rem_euclid(7) as usize]) + 12 * x.div_euclid(7)
}

fn bpm_range(g: Genre) -> (i32, i32) {
    match g {
        Genre::TrapDrill => (130, 150),
        Genre::AmapianoAfro => (108, 114),
        Genre::PopRnb => (96, 118),
        Genre::HouseEdm => (122, 128),
        Genre::LofiChill => (70, 86),
        Genre::ReggaetonDancehall => (88, 98),
        Genre::RockSynthwave => (104, 128),
        Genre::JazzNeoSoul => (86, 108),
    }
}

fn pick_scale(g: Genre, e: Emotion, r: &mut Rng) -> Scale {
    use Scale::*;
    let drill = matches!(g, Genre::TrapDrill);
    let list: &[Scale] = match e {
        Emotion::Dark if drill => &[Minor, Phrygian, Phrygian, HarmonicMinor],
        Emotion::Dark => &[Minor, Phrygian, HarmonicMinor],
        Emotion::Sad => &[Minor, Minor, Dorian],
        Emotion::Uplifting if matches!(g, Genre::HouseEdm) => &[Major, Lydian, Mixolydian],
        Emotion::Uplifting => &[Major, Major, Mixolydian, Lydian],
        Emotion::Dreamy => &[Lydian, Major, Dorian],
        Emotion::Hard => &[Phrygian, HarmonicMinor, Minor],
        Emotion::Soulful if matches!(g, Genre::JazzNeoSoul) => &[Dorian, Mixolydian, Dorian],
        Emotion::Soulful => &[Dorian, Minor, Major],
    };
    *r.pick(list)
}

/// The usual progressions, as scale degrees (0 = I) of four chords.
fn progressions(scale: Scale, g: Genre) -> &'static [[u8; 4]] {
    if scale == Scale::Phrygian {
        return &[[0, 1, 0, 6], [0, 1, 2, 1], [0, 5, 6, 1], [0, 6, 1, 0]];
    }
    if scale.minor() {
        return match g {
            Genre::TrapDrill => &[[0, 5, 2, 6], [0, 6, 5, 6], [0, 3, 6, 2], [0, 5, 6, 4]],
            Genre::JazzNeoSoul | Genre::LofiChill => &[[0, 3, 6, 2], [1, 4, 0, 5], [0, 5, 1, 4], [0, 6, 5, 4]],
            Genre::HouseEdm => &[[0, 5, 2, 6], [0, 2, 6, 5], [5, 6, 0, 0], [0, 6, 5, 6]],
            _ => &[[0, 5, 2, 6], [0, 3, 6, 2], [0, 6, 5, 6], [0, 2, 5, 6], [0, 3, 4, 0]],
        };
    }
    match g {
        Genre::JazzNeoSoul | Genre::LofiChill => &[[1, 4, 0, 5], [0, 5, 1, 4], [2, 5, 1, 4], [0, 2, 3, 4]],
        Genre::AmapianoAfro => &[[0, 4, 5, 3], [0, 3, 0, 4], [5, 3, 0, 4], [0, 5, 3, 4]],
        _ => &[[0, 4, 5, 3], [5, 3, 0, 4], [0, 5, 3, 4], [3, 0, 4, 5], [0, 3, 4, 3]],
    }
}

/// A chord's name from its notes' semitones above the root (`3`, `4` thirds, then the extensions).
fn chord_words(iv: &[i32]) -> (&'static str, String) {
    let has = |n: i32| iv.contains(&n);
    let third = if has(3) { 3 } else { 4 };
    let fifth = if has(6) { 6 } else if has(8) { 8 } else { 7 };
    let (quality, roman_minor) = match (third, fifth) {
        (3, 6) => ("dim", true),
        (3, _) => ("m", true),
        (4, 8) => ("aug", false),
        _ => ("", false),
    };
    let seventh = if has(11) { Some(11) } else if has(10) { Some(10) } else if has(9) && quality == "dim" { Some(9) } else { None };
    let ninth = has(14);
    let thirteenth = has(21);
    let ext = match (quality, seventh, ninth, thirteenth) {
        ("dim", Some(9), _, _) => "7".to_string(),
        ("dim", Some(10), _, _) => "7".to_string(),
        (_, Some(11), true, _) => "maj9".into(),
        (_, Some(11), _, _) => "maj7".into(),
        (_, Some(10), true, true) => "13".into(),
        (_, Some(10), true, _) => "9".into(),
        (_, Some(10), _, _) => "7".into(),
        (_, None, true, _) => "add9".into(),
        _ => String::new(),
    };
    let q = match (quality, seventh) {
        ("dim", Some(10)) => "m7b5-",
        ("dim", Some(9)) => "dim-",
        ("dim", _) => "dim",
        (q, _) => q,
    };
    let _ = roman_minor;
    // A diminished chord with a minor seventh reads m7b5; with a diminished seventh, dim7.
    match q {
        "m7b5-" => ("m7b5", String::new()),
        "dim-" => ("dim7", String::new()),
        _ => (q, ext),
    }
}

fn chord_label(root: u8, iv: &[i32], degree: i32, minor_degree: bool) -> (String, String) {
    let (q, ext) = chord_words(iv);
    let name = format!("{}{q}{ext}", note_name(root));
    const ROMAN: [&str; 7] = ["I", "II", "III", "IV", "V", "VI", "VII"];
    let r = ROMAN[degree.rem_euclid(7) as usize];
    let r = if minor_degree { r.to_lowercase() } else { r.to_string() };
    let suffix = match q {
        "dim" => "°".to_string() + &ext,
        "m7b5" => "ø7".to_string(),
        "dim7" => "°7".to_string(),
        "aug" => "+".to_string() + &ext,
        "m" | "" => ext,
        other => other.to_string() + &ext,
    };
    (name, format!("{r}{suffix}"))
}

/// The notes of the chord on scale degree `d`, stacked in thirds, as (key, semitones above the root) before voicing.
fn stack(scale: Scale, tonic: u8, d: i32, cx: Complexity) -> Vec<i32> {
    let steps: &[i32] = match cx {
        Complexity::Triads => &[0, 2, 4],
        Complexity::Sevenths => &[0, 2, 4, 6],
        Complexity::Ninths => &[0, 2, 4, 6, 8],
        Complexity::Jazz => &[0, 2, 4, 6, 8, 12],
    };
    let root = scale_key(scale, tonic, d);
    let mut out = vec![root];
    for s in &steps[1..] {
        let k = scale_key(scale, tonic, d + s);
        let iv = k - root;
        // A flat ninth is a clash, and a thirteenth only sounds when it is a major sixth.
        let keep = match *s {
            8 => iv % 12 != 1,
            12 => iv % 12 == 9,
            _ => true,
        };
        if keep {
            out.push(k);
        }
    }
    out
}

/// The voicing of `abs` (a stack of keys, root first) nearest to `prev` (or to the middle of the range).
fn voice(abs: &[i32], prev: Option<&[u8]>) -> Vec<u8> {
    let n = abs.len();
    let mut best: Option<(f32, Vec<i32>)> = None;
    for inv in 0..n {
        let mut v: Vec<i32> = abs.iter().enumerate().map(|(i, k)| if i < inv { k + 12 } else { *k }).collect();
        v.sort_unstable();
        for shift in -2..=1 {
            let w: Vec<i32> = v.iter().map(|k| k + 12 * shift).collect();
            if w[0] < 48 || w[n - 1] > 79 {
                continue;
            }
            let cost = match prev {
                Some(p) => {
                    let m = p.len().min(n);
                    (0..m).map(|i| (i32::from(p[p.len() - m + i]) - w[n - m + i]).abs() as f32).sum::<f32>() + 3.0 * (p.len() as f32 - n as f32).abs()
                }
                None => w.iter().map(|k| (*k as f32 - 62.0).abs()).sum::<f32>() / n as f32,
            };
            if best.as_ref().is_none_or(|(c, _)| cost < *c) {
                best = Some((cost, w));
            }
        }
    }
    best.map_or_else(|| abs.iter().map(|k| (*k).clamp(0, 127) as u8).collect(), |(_, w)| w.into_iter().map(|k| k as u8).collect())
}

fn make_chord(scale: Scale, tonic: u8, d: i32, cx: Complexity, start_bar: u8, bars: u8, prev: Option<&[u8]>, dominant: bool) -> Chord {
    let mut abs = stack(scale, tonic, d, cx);
    let mut minor_degree = false;
    if dominant {
        // A dominant seventh on the fifth degree (the harmonic minor's chord in any scale).
        let root = scale_key(scale, tonic, 4);
        abs = [0, 4, 7, 10, 14, 21].iter().take(match cx { Complexity::Triads => 3, Complexity::Sevenths => 4, Complexity::Ninths => 5, Complexity::Jazz => 6 }).map(|i| root + i).collect();
        if cx == Complexity::Jazz {
            abs.pop();
            abs.push(root + 21);
        }
    }
    let root_key = abs[0];
    let iv: Vec<i32> = abs.iter().map(|k| k - root_key).collect();
    if !dominant {
        minor_degree = iv.contains(&3);
    }
    let root_pc = (root_key.rem_euclid(12)) as u8;
    let (name, mut roman) = chord_label(root_pc, &iv, if dominant { 4 } else { d }, minor_degree);
    // A degree lower or higher than the major scale's gets a flat or a sharp (bII in Phrygian).
    let deg = if dominant { 4 } else { d.rem_euclid(7) as usize };
    let diff = i32::from(if dominant { 7 } else { scale.intervals()[deg] }) - [0, 2, 4, 5, 7, 9, 11][deg];
    if diff < 0 {
        roman.insert(0, 'b');
    } else if diff > 0 {
        roman.insert(0, '#');
    }
    Chord { start_bar, bars, root: root_pc, name, roman, notes: voice(&abs, prev) }
}

fn build_chords(s: &Settings, scale: Scale, r: &mut Rng) -> Vec<Chord> {
    let table = progressions(scale, s.genre);
    let base = *r.pick(table);
    let bars = s.bars.clamp(4, 16);
    let mut out: Vec<Chord> = Vec::new();
    // 4 bars: a chord a bar. 8 and 16: either each chord for two bars, or the four twice (the second ending on the dominant).
    let slow = bars > 4 && r.chance(0.4);
    let mut at = 0u8;
    let mut pass = 0;
    while at < bars {
        for (i, d) in base.iter().enumerate() {
            let len = if slow { 2 } else { 1 };
            if at >= bars {
                break;
            }
            let last = i == 3 && pass % 2 == 1 && !slow;
            let dominant = last && s.complexity != Complexity::Triads && s.complexity as usize >= 1 && *d != 4 && r.chance(0.6);
            let prev = out.last().map(|c| c.notes.clone());
            let len = len.min(bars - at);
            out.push(make_chord(scale, s.tonic, i32::from(*d), s.complexity, at, len, prev.as_deref(), dominant));
            at += len;
        }
        pass += 1;
    }
    out
}

fn chord_at(chords: &[Chord], bar: u8) -> &Chord {
    chords.iter().find(|c| bar >= c.start_bar && bar < c.start_bar + c.bars).unwrap_or(&chords[chords.len() - 1])
}

fn clampv(v: i32) -> u8 {
    v.clamp(1, 127) as u8
}

/// Chord rhythm of a genre: (start step, steps) in a bar, and the legato fraction and strum (ticks a note) of it.
fn chord_rhythm(g: Genre, e: Emotion, r: &mut Rng) -> (Vec<(u32, u32)>, f32, u32) {
    let sustain = vec![(0, 16)];
    match g {
        Genre::TrapDrill => (if e == Emotion::Hard { vec![(0, 6), (6, 2), (8, 8)] } else { sustain }, 0.95, 0),
        Genre::AmapianoAfro => (vec![(0, 2), (3, 2), (6, 2), (8, 2), (11, 2), (14, 2)], 0.8, 0),
        Genre::PopRnb => (if r.chance(0.5) { vec![(0, 6), (6, 6), (12, 4)] } else { sustain }, 0.92, if e == Emotion::Soulful { 5 } else { 0 }),
        Genre::HouseEdm => (if r.chance(0.5) { vec![(2, 2), (6, 2), (10, 2), (14, 2)] } else { vec![(0, 4), (4, 4), (8, 4), (12, 4)] }, 0.8, 0),
        Genre::LofiChill => (vec![(0, 10), (10, 6)], 0.95, 6),
        Genre::ReggaetonDancehall => (vec![(0, 6), (6, 2), (8, 6), (14, 2)], 0.85, 0),
        Genre::RockSynthwave => (if r.chance(0.5) { vec![(0, 4), (4, 4), (8, 4), (12, 4)] } else { sustain }, 0.9, 0),
        Genre::JazzNeoSoul => (vec![(0, 5), (6, 3), (10, 6)], 0.9, 5),
    }
}

fn gen_chords(idea: &Idea, r: &mut Rng) -> Vec<Note> {
    let s = &idea.settings;
    let (rhythm, legato, strum) = chord_rhythm(s.genre, s.emotion, r);
    let mut out = Vec::new();
    for c in &idea.chords {
        for b in 0..c.bars {
            for (ri, (st, steps)) in rhythm.iter().enumerate() {
                let t0 = (u32::from(c.start_bar + b)) * BAR + st * STEP;
                let len = ((*steps * STEP) as f32 * legato) as u32;
                for (i, k) in c.notes.iter().enumerate() {
                    let off = (i as u32 * strum).min(len / 2);
                    let vel = 74 + r.range(-6, 8) - if ri % 2 == 1 { 6 } else { 0 };
                    out.push(Note { start: t0 + off, len: len.saturating_sub(off).max(STEP / 2), key: *k, vel: clampv(vel) });
                }
            }
        }
    }
    out
}

/// The degree classes (0..7) of a chord's tones, for the melody.
fn chord_degrees(idea: &Idea, c: &Chord) -> Vec<i32> {
    let iv = idea.scale.intervals();
    c.notes
        .iter()
        .filter_map(|k| {
            let rel = (i32::from(*k) - i32::from(idea.settings.tonic)).rem_euclid(12);
            iv.iter().position(|i| i32::from(*i) == rel).map(|p| p as i32)
        })
        .collect()
}

fn gen_melody(idea: &Idea, r: &mut Rng) -> Vec<Note> {
    let s = &idea.settings;
    let bars = i32::from(s.bars);
    let (lo, hi) = match s.emotion {
        Emotion::Dark | Emotion::Hard => (62, 82),
        Emotion::Uplifting => (66, 90),
        _ => (64, 86),
    };
    let density = match s.genre {
        Genre::TrapDrill => 3,
        Genre::AmapianoAfro | Genre::ReggaetonDancehall => 5,
        Genre::LofiChill | Genre::JazzNeoSoul => 4,
        _ => 4,
    } + i32::from(matches!(s.emotion, Emotion::Hard | Emotion::Uplifting));
    // Two bars of rhythm, the A and the B of every four-bar phrase.
    let weights = [5, 1, 2, 1, 4, 1, 2, 1, 5, 1, 2, 1, 4, 1, 3, 1];
    let motif = |r: &mut Rng| -> Vec<u32> {
        let mut onsets = vec![0u32];
        let mut tries = 0;
        while (onsets.len() as i32) < density && tries < 60 {
            tries += 1;
            let st = r.below(16) as u32;
            if onsets.contains(&st) || !r.chance(weights[st as usize] as f32 / 6.0) {
                continue;
            }
            onsets.push(st);
        }
        onsets.sort_unstable();
        onsets
    };
    let a = motif(r);
    let b = motif(r);
    let mut out = Vec::new();
    let mut x: i32 = 7 + 2;
    let centre = (lo + hi) / 2;
    let mut dir = 1;
    for bar in 0..bars {
        let chord = chord_at(&idea.chords, bar as u8);
        let tones = chord_degrees(idea, chord);
        let phrase_bar = bar % 4;
        let mut onsets = if phrase_bar % 2 == 0 { a.clone() } else { b.clone() };
        // The third bar is the first again with one onset moved; the last bar of a phrase ends on a long note.
        if phrase_bar == 2 && onsets.len() > 2 {
            let i = 1 + r.below(onsets.len() - 1);
            onsets[i] = (onsets[i] + 2).min(15);
            onsets.sort_unstable();
            onsets.dedup();
        }
        if phrase_bar == 3 {
            onsets.truncate((onsets.len() / 2).max(2));
        }
        let last_bar = bar == bars - 1;
        for (i, st) in onsets.iter().enumerate() {
            let next = onsets.get(i + 1).copied().unwrap_or(16);
            let strong = st % 4 == 0;
            let final_note = last_bar && i == onsets.len() - 1;
            if final_note {
                // Home: the tonic, or the chord's root when it is not far.
                let target = if r.chance(0.7) { 0 } else { 4 };
                x = (0..3).map(|o| target + 7 * o).min_by_key(|d| (scale_key(idea.scale, s.tonic, *d) - centre).abs()).unwrap_or(7);
            } else if strong && !tones.is_empty() {
                // The chord tone nearest to the current note.
                let mut best = x;
                let mut bd = i32::MAX;
                for t in &tones {
                    for o in -1..=3 {
                        let c = t + 7 * o;
                        let d = (c - x).abs();
                        let k = scale_key(idea.scale, s.tonic, c);
                        if d < bd && k >= lo && k <= hi {
                            bd = d;
                            best = c;
                        }
                    }
                }
                x = best;
            } else {
                // A step, now and then a leap, with a contour that rises and falls over the phrase.
                let step = match r.below(10) {
                    0..=5 => 1,
                    6..=8 => 2,
                    _ => 3,
                };
                if r.chance(0.3) {
                    dir = -dir;
                }
                let pull = (centre - scale_key(idea.scale, s.tonic, x)).signum();
                let d = if r.chance(0.35) { pull } else { dir };
                x += d * step;
            }
            let mut k = scale_key(idea.scale, s.tonic, x);
            while k > hi {
                x -= 7;
                k = scale_key(idea.scale, s.tonic, x);
                dir = -1;
            }
            while k < lo {
                x += 7;
                k = scale_key(idea.scale, s.tonic, x);
                dir = 1;
            }
            let steps = if final_note { 16 - st } else { (next - st).min(if st % 2 == 0 { 4 } else { 2 }).max(1) };
            let len = (steps * STEP) * 9 / 10;
            let vel = 84 + r.range(-8, 10) + if strong { 6 } else { 0 };
            out.push(Note { start: bar as u32 * BAR + st * STEP, len: len.max(STEP / 2), key: clampv(k), vel: clampv(vel) });
        }
    }
    out
}

/// The steps of a bar the kick plays, for the bass to follow.
fn kick_steps(drums: &[Note], bar: u32) -> Vec<u32> {
    drums.iter().filter(|n| n.key == drum::KICK && n.start / BAR == bar).map(|n| (n.start % BAR) / STEP).collect()
}

/// A key for the pitch class `pc` in `lo..lo + 12`.
fn near(pc: u8, lo: i32) -> i32 {
    lo + (i32::from(pc) - lo).rem_euclid(12)
}

fn bass_kind(g: Genre, e: Emotion) -> BassKind {
    match g {
        Genre::TrapDrill => BassKind::Eight08,
        Genre::AmapianoAfro => BassKind::LogDrum,
        Genre::PopRnb => BassKind::Sub,
        Genre::HouseEdm => BassKind::Synth,
        Genre::LofiChill => BassKind::Pluck,
        Genre::ReggaetonDancehall => BassKind::Eight08,
        Genre::RockSynthwave => BassKind::Synth,
        Genre::JazzNeoSoul => {
            if e == Emotion::Hard { BassKind::Synth } else { BassKind::Pluck }
        }
    }
}

fn gen_bass(idea: &Idea, drums: &[Note], r: &mut Rng) -> Vec<Note> {
    let s = &idea.settings;
    let bars = u32::from(s.bars);
    let mut out = Vec::new();
    let scale = idea.scale;
    let tonic = s.tonic;
    let put = |out: &mut Vec<Note>, bar: u32, st: u32, steps: u32, key: i32, vel: i32| {
        let t = bar * BAR + st * STEP;
        let len = (steps * STEP).min((bar + 1) * BAR - t).saturating_sub(3).max(STEP / 2);
        out.push(Note { start: t, len, key: clampv(key), vel: clampv(vel) });
    };
    for bar in 0..bars {
        let c = chord_at(&idea.chords, bar as u8);
        let root_pc = c.root;
        let (lo, mid) = match idea.bass_kind {
            BassKind::Eight08 | BassKind::Sub => (28, 28),
            BassKind::LogDrum => (40, 40),
            _ => (36, 36),
        };
        let root = near(root_pc, lo);
        let fifth = root + 7;
        let third = near((root_pc + if c.notes.iter().any(|k| (i32::from(*k) - i32::from(root_pc)).rem_euclid(12) == 3) { 3 } else { 4 }) % 12, mid);
        let nxt = chord_at(&idea.chords, (bar + 1).min(bars - 1) as u8);
        let v = |r: &mut Rng| 100 + r.range(-6, 8);
        match s.genre {
            Genre::TrapDrill | Genre::ReggaetonDancehall | Genre::PopRnb => {
                let mut kicks = kick_steps(drums, bar);
                if kicks.is_empty() || kicks[0] != 0 {
                    kicks.insert(0, 0);
                }
                for (i, st) in kicks.iter().enumerate() {
                    let end = kicks.get(i + 1).copied().unwrap_or(16);
                    let mut steps = end - st;
                    if s.genre == Genre::ReggaetonDancehall {
                        steps = steps.min(3);
                    }
                    let key = if s.genre == Genre::PopRnb && i % 2 == 1 && r.chance(0.4) { fifth } else { root };
                    put(&mut out, bar, *st, steps, key, v(r));
                }
                if s.genre == Genre::TrapDrill && r.chance(0.3) && !kicks.contains(&14) {
                    put(&mut out, bar, 14, 2, fifth, 90);
                }
            }
            Genre::AmapianoAfro => {
                let pat: [(u32, u32, i32); 6] = [(0, 2, root), (3, 1, root), (6, 2, fifth), (8, 2, root), (11, 1, root + 12), (14, 2, third.max(root))];
                for (st, steps, k) in pat {
                    if st == 0 || r.chance(0.85) {
                        put(&mut out, bar, st, steps, k, v(r));
                    }
                }
            }
            Genre::HouseEdm => {
                for st in [2, 6, 10, 14] {
                    put(&mut out, bar, st, 2, root, v(r));
                }
            }
            Genre::LofiChill => {
                put(&mut out, bar, 0, 6, root, v(r) - 10);
                if r.chance(0.8) {
                    put(&mut out, bar, 10, 4, fifth, 80);
                }
                if r.chance(0.3) {
                    put(&mut out, bar, 14, 2, root + 12, 70);
                }
            }
            Genre::RockSynthwave => {
                for st in (0..16).step_by(2) {
                    let k = if s.emotion == Emotion::Dreamy || s.emotion == Emotion::Uplifting { if st % 4 == 2 { root + 12 } else { root } } else { root };
                    put(&mut out, bar, st, 2, k, v(r) - if st % 4 == 0 { 0 } else { 8 });
                }
            }
            Genre::JazzNeoSoul => {
                let approach = near(nxt.root, lo + 8) - 1;
                let fifth_ = root + 7;
                let seq = [root, third.max(root), fifth_, approach];
                for (i, k) in seq.iter().enumerate() {
                    put(&mut out, bar, i as u32 * 4, 4, *k, 88 + r.range(-6, 6));
                }
            }
        }
        // Stay in tune with the scale: a bass note off the scale (but for the approach note) would be a mistake.
        let _ = (scale, tonic);
    }
    out
}

fn swing_of(g: Genre) -> u32 {
    match g {
        Genre::AmapianoAfro => 3,
        Genre::LofiChill => 6,
        Genre::JazzNeoSoul => 8,
        Genre::HouseEdm => 1,
        _ => 0,
    }
}

fn gen_drums(idea: &Idea, r: &mut Rng) -> Vec<Note> {
    let s = &idea.settings;
    let bars = u32::from(s.bars);
    let mut out = Vec::new();
    let swing = swing_of(s.genre);
    let hit = |out: &mut Vec<Note>, bar: u32, st: u32, off: u32, key: u8, vel: i32, len: u32| {
        let late = if st % 2 == 1 { swing } else { 0 };
        out.push(Note { start: bar * BAR + st * STEP + off + late, len, key, vel: clampv(vel) });
    };
    for bar in 0..bars {
        let phrase_end = bar % 4 == 3;
        let first = bar % 4 == 0;
        let (kick, snare, clap, hats, open, perc): (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>) = match s.genre {
            Genre::TrapDrill => {
                let kick = if s.emotion == Emotion::Hard || r.chance(0.5) { vec![0, 7, 10] } else { vec![0, 6, 9, 15] };
                let mut k = kick;
                if r.chance(0.4) {
                    k.push(*r.pick(&[3u32, 13, 14]));
                    k.sort_unstable();
                    k.dedup();
                }
                (k, vec![8], vec![8], (0..16).collect(), if r.chance(0.5) { vec![14] } else { vec![] }, vec![])
            }
            Genre::AmapianoAfro => (vec![0, 6, 8, 11], vec![], vec![4, 12], (0..16).collect(), vec![2, 6, 10, 14], vec![3, 7, 13]),
            Genre::PopRnb => (vec![0, 6, 10], vec![4, 12], vec![4, 12], (0..16).step_by(2).collect(), vec![14], vec![]),
            Genre::HouseEdm => (vec![0, 4, 8, 12], vec![], vec![4, 12], (0..16).collect(), vec![2, 6, 10, 14], vec![]),
            Genre::LofiChill => (vec![0, 7, 10], vec![4, 12], vec![], (0..16).step_by(2).collect(), vec![], vec![15]),
            Genre::ReggaetonDancehall => (vec![0, 4, 8, 12], vec![3, 6, 11, 14], vec![3, 11], (0..16).step_by(2).collect(), vec![], vec![]),
            Genre::RockSynthwave => (vec![0, 8, 10], vec![4, 12], vec![], (0..16).step_by(2).collect(), vec![], vec![]),
            Genre::JazzNeoSoul => (vec![0, 7, 10], vec![4, 12], vec![], (0..16).step_by(2).collect(), vec![], vec![9]),
        };
        for st in &kick {
            hit(&mut out, bar, *st, 0, drum::KICK, 108 + r.range(-6, 6), STEP);
        }
        for st in &snare {
            hit(&mut out, bar, *st, 0, drum::SNARE, 100 + r.range(-6, 6), STEP);
        }
        for st in &clap {
            hit(&mut out, bar, *st, 0, drum::CLAP, 92 + r.range(-6, 6), STEP);
        }
        for st in &hats {
            // The hats lean on the beat and keep a little life: accents, and now and then a rest.
            if r.chance(0.07) && st % 4 != 0 {
                continue;
            }
            let accent = if st % 4 == 0 { 20 } else if st % 2 == 0 { 8 } else { 0 };
            hit(&mut out, bar, *st, 0, drum::HAT, 60 + accent + r.range(-8, 8), STEP);
            // Rolls: two or three fast notes in a step, for trap and drill.
            if s.genre == Genre::TrapDrill && st % 2 == 1 && r.chance(0.18) {
                let n = if r.chance(0.5) { 2 } else { 3 };
                for j in 1..n {
                    hit(&mut out, bar, *st, j * (STEP / n), drum::HAT, 54 + j as i32 * 6, STEP / n);
                }
            }
        }
        for st in &open {
            hit(&mut out, bar, *st, 0, drum::OPEN_HAT, 70 + r.range(-6, 6), STEP);
        }
        for st in &perc {
            if r.chance(0.8) {
                hit(&mut out, bar, *st, 0, drum::PERC, 64 + r.range(-8, 8), STEP);
            }
        }
        if first && matches!(s.genre, Genre::RockSynthwave | Genre::HouseEdm) {
            hit(&mut out, bar, 0, 0, drum::CYMBAL, 90, BAR / 2);
        }
        // The end of a phrase: a short roll on the snare or a tom run.
        if phrase_end && r.chance(0.6) && !matches!(s.genre, Genre::LofiChill | Genre::HouseEdm) {
            if r.chance(0.5) {
                for (i, st) in [12u32, 13, 14, 15].iter().enumerate() {
                    hit(&mut out, bar, *st, 0, drum::SNARE, 70 + i as i32 * 10, STEP);
                }
            } else {
                for (i, st) in [12u32, 13, 14, 15].iter().enumerate() {
                    hit(&mut out, bar, *st, 0, if i < 2 { drum::TOM } else { drum::TOM_LOW }, 84, STEP);
                }
            }
        }
    }
    out.sort_by_key(|n| (n.start, n.key));
    out
}

impl Idea {
    /// Writes an idea: the chords first, then the drums, the bass that follows both and the melody over the chords.
    pub fn generate(settings: Settings) -> Idea {
        let mut s = settings;
        s.bars = match s.bars {
            0..=5 => 4,
            6..=11 => 8,
            _ => 16,
        };
        s.tonic %= 12;
        let mut r = Rng::new(s.seed);
        let scale = s.scale.unwrap_or_else(|| pick_scale(s.genre, s.emotion, &mut r));
        let (lo, hi) = bpm_range(s.genre);
        let bpm = s.bpm.filter(|b| b.is_finite() && *b > 20.0).unwrap_or_else(|| r.range(lo, hi) as f32);
        let chords = build_chords(&s, scale, &mut r);
        let bass_kind = bass_kind(s.genre, s.emotion);
        let mut idea = Idea { settings: s, scale, bpm, bass_kind, chords, layers: Default::default() };
        for l in [Layer::Chords, Layer::Drums, Layer::Bass, Layer::Melody] {
            let seed = r.next();
            idea.write(l, seed);
        }
        idea
    }

    pub fn notes(&self, layer: Layer) -> &[Note] {
        &self.layers[layer as usize]
    }

    /// Takes `layer` from `other` (the chord layer brings the progression along): what a locked layer keeps when the
    /// rest is written again.
    pub fn take(&mut self, layer: Layer, other: &Idea) {
        self.layers[layer as usize] = other.layers[layer as usize].clone();
        if layer == Layer::Chords {
            self.chords = other.chords.clone();
        }
    }

    /// Writes `layer` again with `seed` over the other layers as they are (new chords leave the melody and bass as
    /// they were: write those again after them to make them follow).
    pub fn regenerate(&mut self, layer: Layer, seed: u64) {
        if layer == Layer::Chords {
            let mut r = Rng::new(seed);
            let s = self.settings.clone();
            self.chords = build_chords(&s, self.scale, &mut r);
        }
        self.write(layer, seed);
    }

    fn write(&mut self, layer: Layer, seed: u64) {
        let mut r = Rng::new(seed);
        let notes = match layer {
            Layer::Chords => gen_chords(self, &mut r),
            Layer::Melody => gen_melody(self, &mut r),
            Layer::Drums => gen_drums(self, &mut r),
            Layer::Bass => {
                let drums = self.layers[Layer::Drums as usize].clone();
                gen_bass(self, &drums, &mut r)
            }
        };
        let end = u32::from(self.settings.bars) * BAR;
        self.layers[layer as usize] = notes
            .into_iter()
            .filter(|n| n.start < end)
            .map(|mut n| {
                n.len = n.len.min(end - n.start).max(1);
                n
            })
            .collect();
    }

    /// The scale's name with its tonic: "A Phrygian".
    pub fn scale_name(&self) -> String {
        format!("{} {}", note_name(self.settings.tonic), self.scale.name())
    }

    /// Whether `key` is a note of the idea's scale.
    pub fn in_scale(&self, key: u8) -> bool {
        let rel = (i32::from(key) - i32::from(self.settings.tonic)).rem_euclid(12);
        self.scale.intervals().iter().any(|i| i32::from(*i) == rel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_setting() -> Vec<Settings> {
        let mut v = Vec::new();
        for g in Genre::ALL {
            for e in Emotion::ALL {
                for (i, cx) in Complexity::ALL.iter().enumerate() {
                    let bars = [4, 8, 16][i % 3];
                    v.push(Settings { genre: *g, emotion: *e, bars, complexity: *cx, tonic: ((i * 5 + *g as usize) % 12) as u8, scale: None, bpm: None, seed: 7 + i as u64 * 13 + *e as u64 });
                }
            }
        }
        v
    }

    #[test]
    fn every_genre_and_emotion_gives_four_layers_inside_the_bars() {
        for s in every_setting() {
            let idea = Idea::generate(s.clone());
            let end = u32::from(idea.settings.bars) * BAR;
            for l in Layer::ALL {
                let n = idea.notes(l);
                assert!(!n.is_empty(), "{:?} {:?} {l:?}", s.genre, s.emotion);
                for x in n {
                    assert!(x.start < end && x.start + x.len <= end && x.len > 0, "{:?} {l:?} {x:?}", s.genre);
                    assert!((1..=127).contains(&x.key) && (1..=127).contains(&x.vel));
                }
            }
            assert!(idea.bpm >= 60.0 && idea.bpm <= 160.0, "{}", idea.bpm);
            let bars: u32 = idea.chords.iter().map(|c| u32::from(c.bars)).sum();
            assert_eq!(bars, u32::from(idea.settings.bars), "the chords fill the bars");
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_idea_and_another_seed_another_one() {
        let s = Settings { genre: Genre::PopRnb, emotion: Emotion::Uplifting, seed: 5, ..Settings::default() };
        let a = Idea::generate(s.clone());
        assert_eq!(a, Idea::generate(s.clone()));
        let b = Idea::generate(Settings { seed: 6, ..s });
        assert_ne!(a.notes(Layer::Melody), b.notes(Layer::Melody));
        assert_ne!(a.chords, b.chords);
    }

    #[test]
    fn the_chords_and_the_melody_stay_in_the_scale() {
        for s in every_setting() {
            let idea = Idea::generate(s.clone());
            for n in idea.notes(Layer::Melody) {
                assert!(idea.in_scale(n.key), "{:?} {:?} {}: key {} in {}", s.genre, s.emotion, s.complexity.name(), n.key, idea.scale_name());
            }
            if s.complexity == Complexity::Triads {
                for n in idea.notes(Layer::Chords) {
                    assert!(idea.in_scale(n.key), "{:?} chord key {} in {}", s.genre, n.key, idea.scale_name());
                }
            }
        }
    }

    #[test]
    fn the_chords_are_named_and_voiced_smoothly() {
        let s = Settings { genre: Genre::LofiChill, emotion: Emotion::Sad, scale: Some(Scale::Minor), tonic: 9, complexity: Complexity::Sevenths, bars: 4, seed: 3, ..Settings::default() };
        let idea = Idea::generate(s);
        assert_eq!(idea.scale_name(), "A Minor");
        assert_eq!(idea.chords.len(), 4);
        let first = &idea.chords[0];
        assert!(["Am7", "Dm7", "Bm7b5", "Cmaj7", "Em7", "Fmaj7", "G7"].contains(&first.name.as_str()), "{}", first.name);
        for c in &idea.chords {
            assert!(c.notes.windows(2).all(|w| w[0] < w[1]), "sorted {c:?}");
            assert!(c.notes[0] >= 48 && *c.notes.last().unwrap() <= 79);
        }
        // Voice leading: no chord jumps more than an octave in its average.
        for w in idea.chords.windows(2) {
            let (a, b) = (&w[0].notes, &w[1].notes);
            let m = a.len().min(b.len());
            let move_total: i32 = (0..m).map(|i| (i32::from(a[a.len() - m + i]) - i32::from(b[b.len() - m + i])).abs()).sum();
            assert!(move_total <= 8 * m as i32, "{} -> {}: {move_total}", w[0].name, w[1].name);
        }
        let jazz = Idea::generate(Settings { complexity: Complexity::Jazz, scale: Some(Scale::Dorian), seed: 9, ..Settings::default() });
        assert!(jazz.chords.iter().any(|c| c.notes.len() >= 5), "extended chords");
    }

    #[test]
    fn the_roman_numerals_and_names_follow_the_degree() {
        let c = make_chord(Scale::Minor, 9, 5, Complexity::Triads, 0, 1, None, false);
        assert_eq!((c.name.as_str(), c.roman.as_str()), ("F", "bVI"));
        let c = make_chord(Scale::Phrygian, 9, 1, Complexity::Triads, 0, 1, None, false);
        assert_eq!((c.name.as_str(), c.roman.as_str()), ("A#", "bII"));
        let c = make_chord(Scale::Minor, 9, 0, Complexity::Sevenths, 0, 1, None, false);
        assert_eq!((c.name.as_str(), c.roman.as_str()), ("Am7", "i7"));
        let c = make_chord(Scale::Minor, 9, 1, Complexity::Sevenths, 0, 1, None, false);
        assert_eq!((c.name.as_str(), c.roman.as_str()), ("Bm7b5", "iiø7"));
        let c = make_chord(Scale::Major, 0, 4, Complexity::Sevenths, 0, 1, None, false);
        assert_eq!((c.name.as_str(), c.roman.as_str()), ("G7", "V7"));
        let c = make_chord(Scale::Major, 0, 0, Complexity::Ninths, 0, 1, None, false);
        assert_eq!(c.name, "Cmaj9");
        let c = make_chord(Scale::Minor, 9, 0, Complexity::Sevenths, 0, 1, None, true);
        assert_eq!(c.name, "E7");
    }

    #[test]
    fn the_bass_starts_each_bar_on_the_chords_root_and_the_808_follows_the_kick() {
        for s in every_setting() {
            let idea = Idea::generate(s.clone());
            for bar in 0..u32::from(idea.settings.bars) {
                let c = chord_at(&idea.chords, bar as u8);
                let first = idea.notes(Layer::Bass).iter().filter(|n| n.start / BAR == bar).min_by_key(|n| n.start).expect("a bass note in each bar");
                let first_step = if s.genre == Genre::HouseEdm { 2 * STEP } else { 0 };
                assert_eq!(first.start % BAR, first_step, "{:?}: the bass starts where its pattern does", s.genre);
                assert_eq!(first.key % 12, c.root, "{:?} bar {bar}: {} on {}", s.genre, first.key, c.name);
            }
            let k = idea.notes(Layer::Bass).iter().map(|n| n.key).min().unwrap();
            assert!(k >= 24, "{k}");
        }
        let idea = Idea::generate(Settings { genre: Genre::TrapDrill, ..Settings::default() });
        let kicks: Vec<u32> = idea.notes(Layer::Drums).iter().filter(|n| n.key == drum::KICK).map(|n| n.start).collect();
        for b in idea.notes(Layer::Bass) {
            assert!(kicks.contains(&b.start) || b.start % BAR == 14 * STEP, "bass at {} is not on a kick", b.start);
        }
    }

    #[test]
    fn the_drums_have_the_backbone_of_their_genre() {
        for g in Genre::ALL {
            let idea = Idea::generate(Settings { genre: *g, bars: 4, seed: 11, ..Settings::default() });
            let d = idea.notes(Layer::Drums);
            let has = |k: u8| d.iter().any(|n| n.key == k);
            assert!(has(drum::KICK) && has(drum::HAT), "{g:?}");
            assert!(has(drum::SNARE) || has(drum::CLAP), "{g:?} has a backbeat");
        }
        let house = Idea::generate(Settings { genre: Genre::HouseEdm, bars: 4, ..Settings::default() });
        let kicks = house.notes(Layer::Drums).iter().filter(|n| n.key == drum::KICK).count();
        assert_eq!(kicks, 16, "four on the floor");
        let amap = Idea::generate(Settings { genre: Genre::AmapianoAfro, bars: 4, ..Settings::default() });
        assert!(amap.notes(Layer::Drums).iter().any(|n| n.start % STEP != 0), "the swing moves the offbeats");
    }

    #[test]
    fn one_layer_can_be_written_again_and_the_others_stay() {
        let mut idea = Idea::generate(Settings { seed: 21, ..Settings::default() });
        let (chords, drums, bass, melody) = (idea.notes(Layer::Chords).to_vec(), idea.notes(Layer::Drums).to_vec(), idea.notes(Layer::Bass).to_vec(), idea.notes(Layer::Melody).to_vec());
        idea.regenerate(Layer::Melody, 999);
        assert_ne!(idea.notes(Layer::Melody), melody.as_slice());
        assert_eq!((idea.notes(Layer::Chords), idea.notes(Layer::Drums), idea.notes(Layer::Bass)), (chords.as_slice(), drums.as_slice(), bass.as_slice()));
        idea.regenerate(Layer::Drums, 5);
        assert_ne!(idea.notes(Layer::Drums), drums.as_slice());
        idea.regenerate(Layer::Chords, 77);
        idea.regenerate(Layer::Bass, 78);
        idea.regenerate(Layer::Melody, 79);
        for n in idea.notes(Layer::Melody) {
            assert!(idea.in_scale(n.key));
        }
    }

    #[test]
    fn the_tonic_the_scale_the_tempo_and_odd_bar_counts_are_respected() {
        let idea = Idea::generate(Settings { tonic: 2, scale: Some(Scale::Dorian), bpm: Some(101.0), bars: 7, ..Settings::default() });
        assert_eq!((idea.scale, idea.bpm, idea.settings.bars), (Scale::Dorian, 101.0, 8));
        assert_eq!(idea.scale_name(), "D Dorian");
        assert!(idea.in_scale(62) && !idea.in_scale(63));
        let idea = Idea::generate(Settings { bars: 30, tonic: 40, ..Settings::default() });
        assert_eq!((idea.settings.bars, idea.settings.tonic), (16, 4));
    }
}
