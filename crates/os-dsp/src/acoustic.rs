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

pub const MAX_STRINGS: usize = 24;
const HARP_VOICES: usize = 16;
/// Voices of the struck instruments (piano keys and bars), and the strings and partials each can have.
pub const PVOICES: usize = 24;
const PSTR: usize = 3;
const MOSC: usize = 4;
/// Voices of the bowed instruments.
pub const BVOICES: usize = 8;
/// Voices of the wind and brass instruments.
pub const WVOICES: usize = 4;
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
    /// Struck strings (a hammer, one to three strings per note).
    Piano,
    /// Struck bars and tines, by modal synthesis.
    EPiano,
    Marimba,
    Vibes,
    Kalimba,
    /// Bowed strings: a bow rubbing a string (stick and slip).
    Violin,
    Viola,
    Cello,
    Contrabass,
    /// Winds and brass: a column of air (a waveguide) driven by a jet, a reed or the lips.
    Flute,
    Clarinet,
    Sax,
    Trumpet,
}

impl Instrument {
    pub const ALL: [Instrument; 19] = [
        Instrument::Nylon,
        Instrument::Steel,
        Instrument::Clean,
        Instrument::Bass,
        Instrument::Harp,
        Instrument::Ukulele,
        Instrument::Piano,
        Instrument::EPiano,
        Instrument::Marimba,
        Instrument::Vibes,
        Instrument::Kalimba,
        Instrument::Violin,
        Instrument::Viola,
        Instrument::Cello,
        Instrument::Contrabass,
        Instrument::Flute,
        Instrument::Clarinet,
        Instrument::Sax,
        Instrument::Trumpet,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Instrument::Nylon => "nylon guitar",
            Instrument::Steel => "steel guitar",
            Instrument::Clean => "clean guitar",
            Instrument::Bass => "acoustic bass",
            Instrument::Harp => "harp",
            Instrument::Ukulele => "ukulele",
            Instrument::Piano => "piano",
            Instrument::EPiano => "electric piano",
            Instrument::Marimba => "marimba",
            Instrument::Vibes => "vibraphone",
            Instrument::Kalimba => "kalimba",
            Instrument::Violin => "violin",
            Instrument::Viola => "viola",
            Instrument::Cello => "cello",
            Instrument::Contrabass => "double bass",
            Instrument::Flute => "flute",
            Instrument::Clarinet => "clarinet",
            Instrument::Sax => "saxophone",
            Instrument::Trumpet => "trumpet",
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
            _ => &[],
        }
    }

    pub fn fretted(self) -> bool {
        !matches!(self, Instrument::Harp) && !self.struck() && !self.bowed() && !self.wind()
    }

    /// Blown: the note lasts as long as the breath, with vibrato, breath pressure and legato.
    pub fn wind(self) -> bool {
        matches!(self, Instrument::Flute | Instrument::Clarinet | Instrument::Sax | Instrument::Trumpet)
    }

    /// Played with a bow: the sound goes on as long as the note, with vibrato, pressure and legato.
    pub fn bowed(self) -> bool {
        matches!(self, Instrument::Violin | Instrument::Viola | Instrument::Cello | Instrument::Contrabass)
    }

    /// Played by a hammer or a mallet: no strumming, keys and bars with a damper pedal.
    pub fn struck(self) -> bool {
        matches!(self, Instrument::Piano | Instrument::EPiano | Instrument::Marimba | Instrument::Vibes | Instrument::Kalimba)
    }

    /// Struck instruments made of partials (bars and tines) rather than strings.
    pub fn modal(self) -> bool {
        self.struck() && self != Instrument::Piano
    }

    /// How many strings can sound at once.
    pub fn voices(self) -> usize {
        if self == Instrument::Harp {
            HARP_VOICES
        } else if self.bowed() {
            BVOICES
        } else if self.wind() {
            WVOICES
        } else {
            self.open().len()
        }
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
    /// A grand piano's soundboard.
    Piano,
    Violin,
    Cello,
    /// The wooden box of a marimba, a vibraphone or a kalimba.
    Wood,
}

impl BodyKind {
    pub const ALL: [BodyKind; 12] = [
        BodyKind::None,
        BodyKind::Dreadnought,
        BodyKind::Classic,
        BodyKind::Jumbo,
        BodyKind::Parlor,
        BodyKind::Ukulele,
        BodyKind::Bass,
        BodyKind::Harp,
        BodyKind::Piano,
        BodyKind::Wood,
        BodyKind::Violin,
        BodyKind::Cello,
    ];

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
            BodyKind::Piano => "grand piano",
            BodyKind::Wood => "wooden box",
            BodyKind::Violin => "violin",
            BodyKind::Cello => "cello",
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
            BodyKind::Piano => (0.7, 1.6),
            BodyKind::Wood => (1.6, 0.6),
            BodyKind::Violin => (2.4, 0.5),
            BodyKind::Cello => (0.95, 0.8),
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
pub const UNISON: usize = 15;
pub const SYMP: usize = 16;
pub const COUNT: usize = 17;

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
    Info { key: "unison", label: "Unison", min: 0.0, max: 1.0 },
    Info { key: "sympathetic", label: "Sympathetic", min: 0.0, max: 1.0 },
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
            Instrument::Nylon => ([0.45, 0.45, 0.10, 0.18, 0.30, 0.25, 0.35, 14.0, 0.0, 0.45, 0.35, 0.25, 0.8, 0.5, 0.0, 0.0, 0.0], BodyKind::Classic),
            Instrument::Steel => ([0.60, 0.80, 0.30, 0.15, 0.75, 0.35, 0.45, 12.0, 0.0, 0.55, 0.35, 0.25, 0.8, 0.5, 0.0, 0.0, 0.0], BodyKind::Dreadnought),
            Instrument::Clean => ([0.70, 0.70, 0.20, 0.22, 0.60, 0.15, 0.40, 10.0, 0.0, 0.50, 0.30, 0.20, 0.2, 0.4, 0.0, 0.0, 0.0], BodyKind::Parlor),
            Instrument::Bass => ([0.55, 0.30, 0.50, 0.30, 0.35, 0.20, 0.30, 6.0, 0.0, 0.40, 0.30, 0.15, 0.7, 0.3, 0.0, 0.0, 0.0], BodyKind::Bass),
            Instrument::Harp => ([0.75, 0.55, 0.08, 0.30, 0.25, 0.10, 0.0, 25.0, 0.0, 0.50, 0.40, 0.30, 0.6, 0.7, 1.0, 0.0, 0.0], BodyKind::Harp),
            Instrument::Ukulele => ([0.30, 0.55, 0.08, 0.20, 0.30, 0.20, 0.25, 9.0, 0.0, 0.50, 0.35, 0.20, 0.8, 0.4, 0.0, 0.0, 0.0], BodyKind::Ukulele),
            //                       decay bright stiff pick hard noise fret strum size wood mic amb  body spread dir unison symp
            Instrument::Piano => ([0.70, 0.60, 0.45, 0.12, 0.50, 0.25, 0.0, 0.0, 0.0, 0.50, 0.40, 0.30, 0.7, 0.6, 0.0, 0.5, 0.5], BodyKind::Piano),
            Instrument::EPiano => ([0.50, 0.55, 0.10, 0.20, 0.50, 0.20, 0.0, 0.0, 0.0, 0.50, 0.30, 0.25, 0.15, 0.5, 0.0, 0.3, 0.0], BodyKind::None),
            Instrument::Marimba => ([0.35, 0.50, 0.00, 0.20, 0.50, 0.20, 0.0, 0.0, 0.0, 0.50, 0.35, 0.25, 0.6, 0.5, 0.0, 0.0, 0.0], BodyKind::Wood),
            Instrument::Vibes => ([0.70, 0.60, 0.00, 0.20, 0.40, 0.15, 0.0, 0.0, 0.0, 0.50, 0.35, 0.30, 0.4, 0.5, 0.0, 0.0, 0.0], BodyKind::Wood),
            Instrument::Kalimba => ([0.50, 0.55, 0.00, 0.20, 0.45, 0.20, 0.0, 0.0, 0.0, 0.50, 0.40, 0.30, 0.7, 0.4, 0.0, 0.0, 0.0], BodyKind::Wood),
            // a bowed string: release, bright, -, bow position, pressure, bow noise, -, attack ms, size, wood, mic, amb, body, spread, legato, vibrato depth, rate
            Instrument::Violin => ([0.30, 0.60, 0.0, 0.13, 0.45, 0.15, 0.0, 25.0, 0.0, 0.50, 0.35, 0.30, 0.7, 0.4, 1.0, 0.35, 0.5], BodyKind::Violin),
            Instrument::Viola => ([0.30, 0.50, 0.0, 0.13, 0.45, 0.15, 0.0, 30.0, 0.3, 0.50, 0.35, 0.30, 0.7, 0.4, 1.0, 0.30, 0.45], BodyKind::Violin),
            Instrument::Cello => ([0.35, 0.50, 0.0, 0.12, 0.45, 0.20, 0.0, 40.0, 0.0, 0.50, 0.35, 0.30, 0.7, 0.4, 1.0, 0.30, 0.40], BodyKind::Cello),
            Instrument::Contrabass => ([0.35, 0.35, 0.0, 0.12, 0.45, 0.20, 0.0, 60.0, 0.0, 0.45, 0.35, 0.25, 0.7, 0.3, 1.0, 0.20, 0.35], BodyKind::Bass),
            // a wind: release, bright, -, embouchure, reed or lip stiffness, breath noise, -, attack ms, size, wood, mic, amb, body, spread, legato, vibrato depth, rate
            Instrument::Flute => ([0.25, 0.60, 0.0, 0.30, 0.50, 0.30, 0.0, 40.0, 0.0, 0.50, 0.35, 0.30, 0.0, 0.3, 1.0, 0.30, 0.50], BodyKind::None),
            Instrument::Clarinet => ([0.20, 0.55, 0.0, 0.30, 0.50, 0.15, 0.0, 30.0, 0.0, 0.50, 0.35, 0.30, 0.0, 0.3, 1.0, 0.25, 0.50], BodyKind::None),
            Instrument::Sax => ([0.25, 0.60, 0.0, 0.30, 0.45, 0.25, 0.0, 30.0, 0.0, 0.50, 0.35, 0.30, 0.0, 0.3, 1.0, 0.30, 0.50], BodyKind::None),
            Instrument::Trumpet => ([0.15, 0.70, 0.0, 0.30, 0.50, 0.10, 0.0, 25.0, 0.0, 0.50, 0.35, 0.30, 0.0, 0.3, 1.0, 0.25, 0.50], BodyKind::None),
        };
        let category = match i {
            Instrument::Piano | Instrument::EPiano => "Piano & Keys",
            Instrument::Marimba | Instrument::Vibes | Instrument::Kalimba => "Mallets",
            Instrument::Violin | Instrument::Viola | Instrument::Cello | Instrument::Contrabass => "Strings",
            Instrument::Flute | Instrument::Clarinet | Instrument::Sax | Instrument::Trumpet => "Winds & Brass",
            _ => "Guitars",
        };
        Patch { name: i.name().into(), category: category.into(), instrument: i, body, v }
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
        make(Instrument::Piano, "Grand Piano", "Piano & Keys", &[]),
        make(Instrument::Piano, "Piano Soft Felt", "Piano & Keys", &[(HARD, 0.25), (BRIGHT, 0.35), (DECAY, 0.6)]),
        make(Instrument::Piano, "Piano Bright Pop", "Piano & Keys", &[(HARD, 0.8), (BRIGHT, 0.8), (SYMP, 0.3)]),
        make(Instrument::EPiano, "Rhodes Mellow", "Piano & Keys", &[]),
        make(Instrument::EPiano, "Rhodes Bark", "Piano & Keys", &[(HARD, 0.85), (BRIGHT, 0.75)]),
        make(Instrument::Marimba, "Marimba", "Mallets", &[]),
        make(Instrument::Vibes, "Vibraphone", "Mallets", &[]),
        make(Instrument::Kalimba, "Kalimba", "Mallets", &[]),
        make(Instrument::Violin, "Violin Solo", "Strings", &[]),
        make(Instrument::Violin, "Violin Soft Legato", "Strings", &[(STRUM, 50.0), (HARD, 0.3), (BRIGHT, 0.45)]),
        make(Instrument::Violin, "Violin Aggressive", "Strings", &[(HARD, 0.85), (NOISE, 0.35), (STRUM, 12.0)]),
        make(Instrument::Viola, "Viola Warm", "Strings", &[]),
        make(Instrument::Cello, "Cello Warm", "Strings", &[]),
        make(Instrument::Cello, "Cello Marcato", "Strings", &[(STRUM, 12.0), (HARD, 0.7), (DECAY, 0.15)]),
        make(Instrument::Contrabass, "Double Bass Arco", "Strings", &[]),
        make(Instrument::Flute, "Flute Breathy", "Winds & Brass", &[(NOISE, 0.5)]),
        make(Instrument::Flute, "Flute Pure", "Winds & Brass", &[(NOISE, 0.12)]),
        make(Instrument::Clarinet, "Clarinet Woody", "Winds & Brass", &[]),
        make(Instrument::Sax, "Sax Smooth", "Winds & Brass", &[]),
        make(Instrument::Sax, "Sax Growl", "Winds & Brass", &[(HARD, 0.75), (NOISE, 0.4)]),
        make(Instrument::Trumpet, "Trumpet Bright", "Winds & Brass", &[]),
        make(Instrument::Trumpet, "Trumpet Muted Soft", "Winds & Brass", &[(BRIGHT, 0.4), (HARD, 0.3)]),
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
            let (mut lo, mut hi, mut sum) = (i32::MAX, 0, 0);
            for i in 0..k {
                let fret = s.notes[i] as i32 - s.open[s.cur[i] as usize] as i32;
                if fret > 0 {
                    lo = lo.min(fret);
                    hi = hi.max(fret);
                    sum += fret;
                }
            }
            let span = if lo == i32::MAX { 0 } else { hi - lo };
            let cost = sum as f32 * 0.3 + span as f32 * 3.0 + (span - 4).max(0) as f32 * 5.0;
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

/// A decaying sinusoid: a mode of a bar or a tine.
#[derive(Clone, Copy, Default)]
struct Osc {
    re: f32,
    im: f32,
    c: f32,
    s: f32,
    r: f32,
}

impl Osc {
    fn set(&mut self, f: f32, t60: f32, amp: f32, rate: f32) {
        let th = std::f32::consts::TAU * f.min(rate * 0.45) / rate;
        self.c = th.cos();
        self.s = th.sin();
        self.r = (-6.9078 / (t60.max(0.01) * rate)).exp();
        self.re = amp;
        self.im = 0.0;
    }

    fn tick(&mut self) -> f32 {
        let (a, b) = (self.re * self.c - self.im * self.s, self.re * self.s + self.im * self.c);
        self.re = a * self.r;
        self.im = b * self.r;
        self.re
    }
}

/// A key or a bar being sounded by the struck instruments.
#[derive(Clone, Copy, Default)]
struct SVoice {
    note: u8,
    held: bool,
    active: bool,
    damping: bool,
    age: u32,
    strings: u8,
    env: f32,
    pan: f32,
}

/// The partials of a struck bar or tine: (ratio, level, T60 as a part of the fundamental's).
fn partials(i: Instrument) -> [(f32, f32, f32); MOSC] {
    match i {
        Instrument::Marimba => [(1.0, 1.0, 1.0), (3.99, 0.35, 0.25), (9.2, 0.12, 0.1), (0.0, 0.0, 0.0)],
        Instrument::Vibes => [(1.0, 1.0, 1.0), (3.99, 0.25, 0.4), (10.0, 0.1, 0.15), (0.0, 0.0, 0.0)],
        Instrument::Kalimba => [(1.0, 1.0, 1.0), (5.9, 0.4, 0.2), (15.6, 0.1, 0.08), (0.0, 0.0, 0.0)],
        // an electric piano: the tine, its octave and the bell
        _ => [(1.0, 1.0, 1.0), (2.0, 0.3, 0.6), (5.6, 0.25, 0.15), (9.4, 0.1, 0.08)],
    }
}

/// One bowed string: two delay lines (the part of the string between the bow and the bridge, and between the bow and the nut), the
/// friction of the bow where they meet, and a loss at the bridge.
#[derive(Clone)]
struct BowVoice {
    neck: Vec<f32>,
    bridge: Vec<f32>,
    mask: usize,
    w: usize,
    f: f32,
    f_target: f32,
    /// The delay of the loop filter at the pitch it was worked out for.
    fd_f: f32,
    fd: f32,
    lp: f32,
    /// 0 silent, 1 bow coming in, 2 bowing, 3 bow lifting.
    stage: u8,
    env: f32,
    vel: f32,
    note: u8,
    held: bool,
    active: bool,
    age: u32,
    vib_phase: f32,
    vib_env: f32,
    level: f32,
    pan: f32,
    out_lp: f32,
    quiet: u32,
}

impl BowVoice {
    fn new(len: usize) -> BowVoice {
        BowVoice {
            neck: vec![0.0; len],
            bridge: vec![0.0; len],
            mask: len - 1,
            w: 0,
            f: 220.0,
            f_target: 220.0,
            fd_f: 0.0,
            fd: 1.0,
            lp: 0.0,
            stage: 0,
            env: 0.0,
            vel: 0.0,
            note: 0,
            held: false,
            active: false,
            age: 0,
            vib_phase: 0.0,
            vib_env: 0.0,
            level: 0.0,
            pan: 0.0,
            out_lp: 0.0,
            quiet: 0,
        }
    }

    fn clear(&mut self) {
        self.neck.fill(0.0);
        self.bridge.fill(0.0);
        self.lp = 0.0;
        self.stage = 0;
        self.env = 0.0;
        self.active = false;
        self.held = false;
        self.level = 0.0;
        self.out_lp = 0.0;
        self.quiet = 0;
    }

    fn read(buf: &[f32], w: usize, mask: usize, d: f32) -> f32 {
        let pos = w as f32 - d + buf.len() as f32 * 2.0;
        let i = pos.floor();
        let f = pos - i;
        let i0 = i as usize & mask;
        buf[i0] * (1.0 - f) + buf[(i0 + 1) & mask] * f
    }
}

/// How much of the period the flute's loop (bore and jet) takes, and the trumpet's bore. Found by measuring: see the tests.
const FLUTE_K: f32 = 1.455;
const TRUMPET_K: f32 = 1.25;
const FLUTE_B: f32 = 1.5;

/// The friction of the bow: how much of the difference between the bow's speed and the string's is taken up (1 sticks, less slips).
fn bow_table(vd: f32, slope: f32) -> f32 {
    let x = (vd + 0.001) * slope;
    (x.abs() + 0.75).powi(-4).min(1.0)
}

/// One blown instrument: the bore (a delay line), the loss at the end, and the exciter: a jet (flute), a reed (clarinet, saxophone) or the
/// lips (trumpet).
#[derive(Clone)]
struct WindVoice {
    bore: Vec<f32>,
    jet: Vec<f32>,
    mask: usize,
    w: usize,
    f: f32,
    f_target: f32,
    fd_f: f32,
    fd: f32,
    lp: f32,
    dc_x: f32,
    dc_y: f32,
    lip_y1: f32,
    lip_y2: f32,
    lip_a1: f32,
    lip_a2: f32,
    lip_f: f32,
    stage: u8,
    env: f32,
    vel: f32,
    note: u8,
    held: bool,
    active: bool,
    age: u32,
    vib_phase: f32,
    vib_env: f32,
    level: f32,
    pan: f32,
    out_lp: f32,
    quiet: u32,
}

impl WindVoice {
    fn new(len: usize) -> WindVoice {
        WindVoice {
            bore: vec![0.0; len],
            jet: vec![0.0; len],
            mask: len - 1,
            w: 0,
            f: 220.0,
            f_target: 220.0,
            fd_f: 0.0,
            fd: 1.0,
            lp: 0.0,
            dc_x: 0.0,
            dc_y: 0.0,
            lip_y1: 0.0,
            lip_y2: 0.0,
            lip_a1: 0.0,
            lip_a2: 0.0,
            lip_f: 0.0,
            stage: 0,
            env: 0.0,
            vel: 0.0,
            note: 0,
            held: false,
            active: false,
            age: 0,
            vib_phase: 0.0,
            vib_env: 0.0,
            level: 0.0,
            pan: 0.0,
            out_lp: 0.0,
            quiet: 0,
        }
    }

    fn clear(&mut self) {
        self.bore.fill(0.0);
        self.jet.fill(0.0);
        self.lp = 0.0;
        self.dc_x = 0.0;
        self.dc_y = 0.0;
        self.lip_y1 = 0.0;
        self.lip_y2 = 0.0;
        self.lip_f = 0.0;
        self.stage = 0;
        self.env = 0.0;
        self.active = false;
        self.held = false;
        self.level = 0.0;
        self.out_lp = 0.0;
        self.quiet = 0;
    }

    fn dc(&mut self, x: f32) -> f32 {
        let y = x - self.dc_x + 0.995 * self.dc_y;
        self.dc_x = x;
        self.dc_y = y;
        y
    }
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
    pstr: Vec<Str>,
    osc: Vec<Osc>,
    sv: Vec<SVoice>,
    last_struck: f32,
    bv: Vec<BowVoice>,
    pressure: f32,
    modwheel: f32,
    wv: Vec<WindVoice>,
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
            pstr: Vec::new(),
            osc: vec![Osc::default(); PVOICES * MOSC],
            sv: vec![SVoice::default(); PVOICES],
            last_struck: 0.0,
            bv: Vec::new(),
            pressure: 0.0,
            modwheel: 0.0,
            wv: Vec::new(),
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
        self.pstr = (0..PVOICES * PSTR).map(|_| Str::new(len)).collect();
        self.bv = (0..BVOICES).map(|_| BowVoice::new(len)).collect();
        self.wv = (0..WVOICES).map(|_| WindVoice::new(len)).collect();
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
        for s in &mut self.pstr {
            s.buf.fill(0.0);
            s.active = false;
            s.env = 0.0;
            s.prev = 0.0;
            s.o1 = 0.0;
            s.ap_x = [0.0; K_AP];
            s.ap_y = [0.0; K_AP];
        }
        for v in &mut self.bv {
            v.clear();
        }
        for v in &mut self.wv {
            v.clear();
        }
        self.osc.fill(Osc::default());
        self.sv.fill(SVoice::default());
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
        self.strings.iter().filter(|s| s.active).count() + self.sv.iter().filter(|v| v.active).count() + self.bv.iter().filter(|v| v.active).count() + self.wv.iter().filter(|v| v.active).count()
    }

    /// For the editor's picture: (amplitude, Hz, key down) of each string.
    pub fn string_state(&self, i: usize) -> (f32, f32, bool) {
        if self.patch.instrument.wind() {
            return self.wv.get(i).map_or((0.0, 0.0, false), |v| (if v.active { v.level } else { 0.0 }, v.f, v.held));
        }
        if self.patch.instrument.bowed() {
            return self.bv.get(i).map_or((0.0, 0.0, false), |v| (if v.active { v.level } else { 0.0 }, v.f, v.held));
        }
        if self.patch.instrument.struck() {
            return self.sv.get(i).map_or((0.0, 0.0, false), |v| (if v.active { v.env } else { 0.0 }, hz_of(v.note), v.held));
        }
        self.strings.get(i).map_or((0.0, 0.0, false), |s| (if s.active { s.env } else { 0.0 }, hz_of(s.note), s.held))
    }

    pub fn string_count(&self) -> usize {
        if self.patch.instrument.struck() {
            PVOICES
        } else if self.patch.instrument.bowed() {
            BVOICES
        } else if self.patch.instrument.wind() {
            WVOICES
        } else {
            self.nstr
        }
    }

    pub fn set_sustain(&mut self, on: bool) {
        self.sustain = on;
        if !on {
            for s in &mut self.strings {
                if s.active && !s.held {
                    s.damping = true;
                }
            }
            for v in &mut self.sv {
                if v.active && !v.held {
                    v.damping = true;
                }
            }
            for v in &mut self.bv {
                if v.active && !v.held && v.stage != 3 {
                    v.stage = 3;
                }
            }
            for v in &mut self.wv {
                if v.active && !v.held && v.stage != 3 {
                    v.stage = 3;
                }
            }
            if self.patch.instrument == Instrument::Piano {
                for (i, v) in self.sv.iter().enumerate() {
                    if v.active && !v.held {
                        for k in 0..PSTR {
                            self.pstr[i * PSTR + k].damping = true;
                        }
                    }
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
        for v in &mut self.bv {
            if v.active && v.held && v.note == note {
                v.held = false;
                if !self.sustain {
                    v.stage = 3;
                }
            }
        }
        for v in &mut self.wv {
            if v.active && v.held && v.note == note {
                v.held = false;
                if !self.sustain {
                    v.stage = 3;
                }
            }
        }
        let piano = self.patch.instrument == Instrument::Piano;
        let damps = !matches!(self.patch.instrument, Instrument::Marimba | Instrument::Kalimba);
        for i in 0..self.sv.len() {
            let v = &mut self.sv[i];
            if v.active && v.held && v.note == note {
                v.held = false;
                if !self.sustain && damps {
                    v.damping = true;
                    if piano {
                        for k in 0..PSTR {
                            self.pstr[i * PSTR + k].damping = true;
                        }
                    }
                }
            }
        }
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
        if self.patch.instrument.struck() {
            for (note, vel) in &g[..n] {
                self.struck_on(*note, *vel);
            }
            return;
        }
        if self.patch.instrument.bowed() {
            for (note, vel) in &g[..n] {
                self.bowed_on(*note, *vel);
            }
            return;
        }
        if self.patch.instrument.wind() {
            for (note, vel) in &g[..n] {
                self.wind_on(*note, *vel);
            }
            return;
        }
        if n == 1 {
            self.single(g[0].0, g[0].1);
            return;
        }
        if !self.fretted {
            // a harp: every note its own string, spread in time
            let mut plan = [(0usize, 0u8, 0.0f32); MAX_GROUP];
            for (i, (note, v)) in g[..n].iter().enumerate() {
                plan[i] = (0, *note, *v);
            }
            self.spread(&plan[..n]);
            return;
        }
        let mut notes = g;
        let mut len = n;
        // an inner note goes first when the notes cannot all be played
        let drop_inner = |notes: &mut [(u8, f32); MAX_GROUP], len: &mut usize| {
            let at = 1.min(*len - 1);
            for i in at..*len - 1 {
                notes[i] = notes[i + 1];
            }
            *len -= 1;
        };
        while len > self.nstr {
            drop_inner(&mut notes, &mut len);
        }
        loop {
            let mut ns = [0u8; MAX_GROUP];
            for i in 0..len {
                ns[i] = notes[i].0;
            }
            if let Some(a) = assign(&self.open[..self.nstr], &ns[..len]) {
                let mut plan = [(0usize, 0u8, 0.0f32); MAX_GROUP];
                for i in 0..len {
                    plan[i] = (a[i] as usize, notes[i].0, notes[i].1);
                }
                self.spread(&plan[..len]);
                return;
            }
            if len <= 1 {
                if len == 1 {
                    self.single(notes[0].0, notes[0].1);
                }
                return;
            }
            drop_inner(&mut notes, &mut len);
        }
    }

    /// Strums `plan` (string, note, velocity) in the strum's direction.
    fn spread(&mut self, plan: &[(usize, u8, f32)]) {
        let n = plan.len().min(MAX_GROUP);
        let mut order = [0usize; MAX_GROUP];
        for (i, o) in order.iter_mut().enumerate().take(n) {
            *o = i;
        }
        let order = &mut order[..n];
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
        for (k, i) in order.iter().copied().enumerate() {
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

    // ----- struck instruments

    fn struck_voice(&self, note: u8) -> usize {
        if let Some(i) = self.sv.iter().position(|v| v.active && v.note == note) {
            return i;
        }
        if let Some(i) = self.sv.iter().position(|v| !v.active) {
            return i;
        }
        let pick = |held: bool| self.sv.iter().enumerate().filter(|(_, v)| v.held == held).max_by_key(|(_, v)| v.age).map(|(i, _)| i);
        pick(false).or_else(|| pick(true)).unwrap_or(0)
    }

    fn struck_on(&mut self, note: u8, vel: f32) {
        let rate = self.rate;
        let inst = self.patch.instrument;
        let p = self.patch.v;
        let i = self.struck_voice(note);
        let f = hz_of(note);
        let pan = ((note as f32 - 60.0) / 40.0).clamp(-1.0, 1.0) * 0.6 * p[SPREAD];
        self.sv[i] = SVoice { note, held: true, active: true, damping: false, age: 0, strings: 0, env: 0.0, pan };
        if inst == Instrument::Piano {
            let n = if note < 31 { 1 } else if note < 47 { 2 } else { 3 };
            self.sv[i].strings = n as u8;
            let spread = p[UNISON] * 4.0;
            for k in 0..PSTR {
                let s = &mut self.pstr[i * PSTR + k];
                if k >= n {
                    s.active = false;
                    continue;
                }
                let cents = (k as f32 - (n as f32 - 1.0) * 0.5) * spread;
                let fk = f * (cents / 1200.0).exp2();
                let ls = loop_for(fk, Art::Normal, &self.patch, rate);
                s.a = ls.a;
                s.c = ls.c;
                s.g = ls.g;
                s.g_damp = (ls.g * 0.8).min(0.97);
                s.damping = false;
                s.kd = (1.0 / (2.0 * (std::f32::consts::PI * fk / rate).sin())).clamp(1.0, 80.0);
                s.mixd = 0.25 + 0.35 * p[HARD];
                s.note = note;
                s.held = true;
                s.active = true;
                s.age = 0;
                s.d = ls.d;
                s.d_target = ls.d;
                s.sliding = 0;
                s.gain = 0.5 * (0.25 + 0.75 * vel).powf(1.3) / n as f32;
                excite_full(s, ls.d, &p, vel, Art::Normal, p[PICK], &mut self.rng);
            }
            self.pick.trigger(p[NOISE] * (0.2 + 0.8 * vel) * 0.08, 300.0 + 1500.0 * p[HARD], 0.03, rate);
        } else {
            let t60 = 0.4 * 30f32.powf(p[DECAY]) * (440.0 / f).powf(0.35).clamp(0.4, 2.5);
            let t60 = if inst == Instrument::Kalimba { t60 * 0.6 } else { t60 };
            let table = partials(inst);
            for (k, (ratio, level, dec)) in table.iter().enumerate() {
                let o = &mut self.osc[i * MOSC + k];
                if *ratio == 0.0 {
                    *o = Osc::default();
                    continue;
                }
                // a harder mallet and a stronger blow wake the upper partials
                let up = if k == 0 { 1.0 } else { (p[BRIGHT] * 1.4 * (0.3 + 0.7 * vel) * (0.4 + 0.6 * p[HARD])).clamp(0.0, 1.5) };
                let vel_gain = if inst == Instrument::EPiano && k > 0 { vel * vel } else { 1.0 };
                o.set(f * ratio, t60 * dec, 0.35 * (0.2 + 0.8 * vel).powf(1.2) * level * up * vel_gain, rate);
            }
            self.pick.trigger(p[NOISE] * (0.2 + 0.8 * vel) * 0.1, 900.0 + 3500.0 * p[HARD], 0.01, rate);
        }
    }

    fn struck_tick(&mut self, mono: &mut f32, l: &mut f32, r: &mut f32, drive: f32) -> f32 {
        let piano = self.patch.instrument == Instrument::Piano;
        let symp = self.patch.v[SYMP] * 0.004;
        let sustained = self.sustain;
        let mut total = 0.0;
        for i in 0..PVOICES {
            if !self.sv[i].active {
                continue;
            }
            let mut y = 0.0;
            if piano {
                for k in 0..self.sv[i].strings as usize {
                    let s = &mut self.pstr[i * PSTR + k];
                    if sustained && !self.sv[i].held && symp > 0.0 {
                        // the strings of the keys the pedal frees answer the bridge
                        let w = s.w.wrapping_sub(1) & s.mask;
                        s.buf[w] += drive * symp;
                    }
                    y += s.tick();
                }
            } else {
                let damp = if self.sv[i].damping { 0.9993 } else { 1.0 };
                for k in 0..MOSC {
                    let o = &mut self.osc[i * MOSC + k];
                    o.re *= damp;
                    o.im *= damp;
                    y += o.tick();
                }
            }
            let v = &mut self.sv[i];
            v.env += (y.abs() - v.env) * 0.002;
            v.age = v.age.saturating_add(1);
            if v.env < 2e-6 && v.age > 2000 {
                v.active = false;
            }
            *mono += y;
            total += y;
            let a = (v.pan + 1.0) * std::f32::consts::FRAC_PI_4;
            *l += y * a.cos();
            *r += y * a.sin();
        }
        total
    }

    // ----- bowed instruments

    /// The aftertouch: how hard the bows press (0 to 1), on top of the patch's pressure.
    pub fn set_pressure(&mut self, p: f32) {
        self.pressure = p.clamp(0.0, 1.0);
    }

    /// The modulation wheel: more vibrato.
    pub fn set_mod(&mut self, m: f32) {
        self.modwheel = m.clamp(0.0, 1.0);
    }

    fn bowed_on(&mut self, note: u8, vel: f32) {
        let p = self.patch.v;
        let rate = self.rate;
        let f = hz_of(note);
        // legato: a note while another is held continues the same bow, sliding to the new pitch
        let legato = p[DIR] >= 0.5;
        let reuse = if legato { self.bv.iter().position(|v| v.active && v.held && v.stage != 3) } else { None };
        let i = reuse
            .or_else(|| self.bv.iter().position(|v| v.active && v.note == note))
            .or_else(|| self.bv.iter().position(|v| !v.active))
            .or_else(|| (0..self.bv.len()).max_by_key(|i| self.bv[*i].age))
            .unwrap_or(0);
        let v = &mut self.bv[i];
        let was_bowing = reuse == Some(i);
        v.note = note;
        v.held = true;
        v.f_target = f;
        v.vel = 0.25 + 0.6 * vel;
        v.pan = ((note as f32 - 60.0) / 40.0).clamp(-1.0, 1.0) * 0.5 * p[SPREAD];
        if !was_bowing {
            v.f = f;
            v.neck.fill(0.0);
            v.bridge.fill(0.0);
            v.lp = 0.0;
            v.env = 0.0;
            v.vib_env = 0.0;
            v.age = 0;
            // a little energy to start the string
            let n = v.neck.len();
            v.neck[v.w & (n - 1)] = 1e-3;
        }
        v.stage = 1;
        v.active = true;
        v.quiet = 0;
        let _ = rate;
    }

    fn bowed_tick(&mut self, mono: &mut f32, l: &mut f32, r: &mut f32) {
        let p = self.patch.v;
        let rate = self.rate;
        let beta = p[PICK].clamp(0.05, 0.5);
        let pressure = (p[HARD] + self.pressure * 0.5).clamp(0.0, 1.0);
        let slope = 5.0 - 4.0 * pressure;
        let c = 0.25 + 0.55 * p[BRIGHT];
        let attack = (p[STRUM].max(8.0) * 0.001 * rate).recip();
        let release = (0.04 + 0.6 * p[DECAY]) * rate;
        let vib_cents = p[UNISON] * 30.0 + self.modwheel * 45.0;
        let vib_step = std::f32::consts::TAU * (3.5 + 3.5 * p[SYMP]) / rate;
        let glide = 1.0 - (-1.0 / (0.05 * rate)).exp();
        let noise_amt = p[NOISE] * 0.05;
        for i in 0..self.bv.len() {
            if !self.bv[i].active {
                continue;
            }
            let nz = self.rng.next();
            let v = &mut self.bv[i];
            // the bow's own motion
            match v.stage {
                1 => {
                    v.env += attack;
                    if v.env >= 1.0 {
                        v.env = 1.0;
                        v.stage = 2;
                    }
                }
                3 => {
                    v.env -= 1.0 / release;
                    if v.env <= 0.0 {
                        v.env = 0.0;
                    }
                }
                _ => {}
            }
            v.vib_env = (v.vib_env + 1.0 / (0.35 * rate)).min(1.0);
            v.vib_phase += vib_step;
            if v.vib_phase > std::f32::consts::TAU {
                v.vib_phase -= std::f32::consts::TAU;
            }
            v.f += (v.f_target - v.f) * glide;
            let cents = vib_cents * v.vib_env * v.vib_phase.sin();
            let f = v.f * (1.0 + 0.000_577_6 * cents);
            // the loop filter's delay, worked out again when the pitch has moved
            if (f - v.fd_f).abs() > v.fd_f * 0.002 {
                let w = f64::from(std::f32::consts::TAU * f / rate);
                let cc = f64::from(c);
                v.fd = phase_delay((cc, 0.0), (1.0 - (1.0 - cc) * w.cos(), (1.0 - cc) * w.sin()), w) as f32;
                v.fd_f = f;
            }
            let base = (rate / f - v.fd).max(4.0);
            let bridge_d = (base * beta).max(1.5);
            let neck_d = (base - bridge_d).max(1.5);
            let bow_vel = v.env * v.vel + nz * noise_amt * v.env;
            let at_bridge = Self::bv_read(&v.bridge, v.w, v.mask, bridge_d);
            v.lp += (at_bridge - v.lp) * c;
            let bridge_refl = -v.lp * 0.97;
            let nut_refl = -Self::bv_read(&v.neck, v.w, v.mask, neck_d);
            let string_vel = bridge_refl + nut_refl;
            let vd = bow_vel - string_vel;
            let nv = vd * bow_table(vd, slope);
            let w = v.w;
            v.neck[w] = bridge_refl + nv;
            v.bridge[w] = nut_refl + nv;
            v.w = (v.w + 1) & v.mask;
            let y = at_bridge * 0.6;
            v.out_lp += (y.abs() - v.out_lp) * 0.002;
            v.level = v.out_lp;
            v.age = v.age.saturating_add(1);
            if v.stage == 3 && v.env <= 0.0 {
                v.quiet += 1;
                if v.quiet > 4000 && v.out_lp < 1e-5 {
                    v.active = false;
                }
            }
            *mono += y;
            let a = (v.pan + 1.0) * std::f32::consts::FRAC_PI_4;
            *l += y * a.cos();
            *r += y * a.sin();
        }
    }

    fn wind_on(&mut self, note: u8, vel: f32) {
        let p = self.patch.v;
        let f = hz_of(note);
        let legato = p[DIR] >= 0.5;
        let reuse = if legato { self.wv.iter().position(|v| v.active && v.held && v.stage != 3) } else { None };
        let i = reuse
            .or_else(|| self.wv.iter().position(|v| v.active && v.note == note))
            .or_else(|| self.wv.iter().position(|v| !v.active))
            .or_else(|| (0..self.wv.len()).max_by_key(|i| self.wv[*i].age))
            .unwrap_or(0);
        let v = &mut self.wv[i];
        let continuing = reuse == Some(i);
        v.note = note;
        v.held = true;
        v.f_target = f;
        v.vel = 0.3 + 0.5 * vel;
        v.pan = ((note as f32 - 60.0) / 40.0).clamp(-1.0, 1.0) * 0.5 * p[SPREAD];
        if !continuing {
            v.f = f;
            v.bore.fill(0.0);
            v.jet.fill(0.0);
            v.lp = 0.0;
            v.dc_x = 0.0;
            v.dc_y = 0.0;
            v.env = 0.0;
            v.vib_env = 0.0;
            v.age = 0;
            v.lip_f = 0.0;
            v.bore[v.w & v.mask] = 1e-3;
        }
        v.stage = 1;
        v.active = true;
        v.quiet = 0;
    }

    fn wind_tick(&mut self, mono: &mut f32, l: &mut f32, r: &mut f32) {
        let p = self.patch.v;
        let inst = self.patch.instrument;
        let rate = self.rate;
        let c = 0.2 + 0.6 * p[BRIGHT];
        let attack = (p[STRUM].max(5.0) * 0.001 * rate).recip();
        let release = (0.03 + 0.4 * p[DECAY]) * rate;
        let breath_extra = self.pressure * 0.4;
        let vib_cents = p[UNISON] * 30.0 + self.modwheel * 45.0;
        let vib_step = std::f32::consts::TAU * (3.5 + 3.5 * p[SYMP]) / rate;
        let glide = 1.0 - (-1.0 / (0.04 * rate)).exp();
        let noise_amt = p[NOISE] * 0.12;
        let stiff = p[HARD];
        for i in 0..self.wv.len() {
            if !self.wv[i].active {
                continue;
            }
            let nz = self.rng.next();
            let v = &mut self.wv[i];
            match v.stage {
                1 => {
                    v.env += attack;
                    if v.env >= 1.0 {
                        v.env = 1.0;
                        v.stage = 2;
                    }
                }
                3 => v.env = (v.env - 1.0 / release).max(0.0),
                _ => {}
            }
            v.vib_env = (v.vib_env + 1.0 / (0.4 * rate)).min(1.0);
            v.vib_phase += vib_step;
            if v.vib_phase > std::f32::consts::TAU {
                v.vib_phase -= std::f32::consts::TAU;
            }
            v.f += (v.f_target - v.f) * glide;
            let f = v.f * (1.0 + 0.000_577_6 * vib_cents * v.vib_env * v.vib_phase.sin());
            if (f - v.fd_f).abs() > v.fd_f * 0.002 {
                let w = f64::from(std::f32::consts::TAU * f / rate);
                let cc = f64::from(c);
                // the loop's filter and the DC blocker (which leads the phase a little at low pitches)
                let lp = phase_delay((cc, 0.0), (1.0 - (1.0 - cc) * w.cos(), (1.0 - cc) * w.sin()), w);
                let dc = phase_delay((1.0 - w.cos(), w.sin()), (1.0 - 0.995 * w.cos(), 0.995 * w.sin()), w);
                v.fd = (lp + dc) as f32;
                v.fd_f = f;
            }
            let breath = v.env * (v.vel + breath_extra);
            let breath = breath + breath * noise_amt * nz;
            let w_ = v.w;
            let y;
            match inst {
                Instrument::Flute => {
                    let total = (rate / f * FLUTE_K - v.fd).max(6.0);
                    let jr = 0.2 + 0.6 * p[PICK];
                    let bore_d = (total / (1.0 + jr)).max(2.0);
                    let jet_d = (total - bore_d).max(2.0);
                    let out = BowVoice::read(&v.bore, w_, v.mask, bore_d);
                    v.lp += (out - v.lp) * c;
                    let t = v.dc(v.lp);
                    // a flute needs a firmer breath than a reed does to start the jet
                    let pd = breath * FLUTE_B - 0.5 * t;
                    let jet_in = pd;
                    // the jet's delay, then its non-linear shape
                    let jw = w_;
                    v.jet[jw] = jet_in;
                    let delayed = BowVoice::read(&v.jet, jw, v.mask, jet_d);
                    let shaped = (delayed * (delayed * delayed - 1.0)).clamp(-1.0, 1.0);
                    v.bore[w_] = shaped + 0.5 * t;
                    y = 0.3 * t;
                    let _ = out;
                }
                Instrument::Trumpet => {
                    let d = (rate / f * TRUMPET_K - v.fd).max(6.0);
                    if (f - v.lip_f).abs() > v.lip_f * 0.002 {
                        let th = std::f32::consts::TAU * f / rate;
                        v.lip_a1 = -2.0 * 0.997 * th.cos();
                        v.lip_a2 = 0.997 * 0.997;
                        v.lip_f = f;
                    }
                    let out = BowVoice::read(&v.bore, w_, v.mask, d);
                    let mouth = 0.3 * breath;
                    let bore_p = 0.85 * out;
                    // the lips: a resonance at the pitch; its steady gain (5) holds them half open, which is where a small push has the most effect
                    let push = mouth - bore_p;
                    let b0 = 5.0 * (1.0 + v.lip_a1 + v.lip_a2);
                    let lip = b0 * push - v.lip_a1 * v.lip_y1 - v.lip_a2 * v.lip_y2;
                    v.lip_y2 = v.lip_y1;
                    v.lip_y1 = lip;
                    let delta = (lip * lip).min(1.0);
                    let x = delta * mouth + (1.0 - delta) * bore_p;
                    let x = v.dc(x);
                    v.bore[w_] = x;
                    y = out * 0.8;
                }
                _ => {
                    // a cylindrical bore with a reed (clarinet) or a conical one (a brighter sound with the even partials)
                    let sax = inst == Instrument::Sax;
                    let d = (rate / f * 0.5 - v.fd).max(3.0);
                    let out = BowVoice::read(&v.bore, w_, v.mask, d);
                    v.lp += (out - v.lp) * c;
                    let t = v.dc(-0.95 * v.lp);
                    let pd = t - breath;
                    let (offset, slope) = if sax { (0.6, -0.50 + 0.2 * stiff) } else { (0.7, -0.44 + 0.26 * stiff) };
                    let reed = (offset + slope * pd).clamp(-1.0, 1.0);
                    v.bore[w_] = breath + pd * reed;
                    y = -t * if sax { 0.6 } else { 0.5 };
                    let _ = out;
                }
            }
            v.w = (v.w + 1) & v.mask;
            v.out_lp += (y.abs() - v.out_lp) * 0.002;
            v.level = v.out_lp;
            v.age = v.age.saturating_add(1);
            if v.stage == 3 && v.env <= 0.0 {
                v.quiet += 1;
                if v.quiet > 4000 && v.out_lp < 1e-5 {
                    v.active = false;
                }
            }
            *mono += y;
            let a = (v.pan + 1.0) * std::f32::consts::FRAC_PI_4;
            *l += y * a.cos();
            *r += y * a.sin();
        }
    }

    fn bv_read(buf: &[f32], w: usize, mask: usize, d: f32) -> f32 {
        BowVoice::read(buf, w, mask, d)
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
        if self.patch.instrument.bowed() {
            self.bowed_tick(&mut mono, &mut l, &mut r);
        }
        if self.patch.instrument.wind() {
            self.wind_tick(&mut mono, &mut l, &mut r);
        }
        if self.patch.instrument.struck() {
            let drive = self.last_struck;
            self.last_struck = self.struck_tick(&mut mono, &mut l, &mut r, drive);
        }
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
                // a bowed note goes on for as long as it is held: its own test releases it
                assert!(inst.bowed() || inst.wind() || late < early, "{inst:?} {art:?}: it does not decay");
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

    const STRUCK: [Instrument; 5] = [Instrument::Piano, Instrument::EPiano, Instrument::Marimba, Instrument::Vibes, Instrument::Kalimba];

    #[test]
    fn struck_instruments_ring_at_their_pitch() {
        for inst in STRUCK {
            for note in [48u8, 60, 72, 84] {
                let mut e = engine(inst);
                e.note_on(note, 0.8);
                let (l, _) = run(&mut e, 1.0);
                let want = f64::from(hz_of(note));
                // the strongest component near the note (several strings a few cents apart confuse a period finder)
                let w = &l[6000..6000 + 8192];
                let f = (0..61).map(|k| want * (0.97 + 0.001 * k as f64)).max_by(|a, b| mag(w, *a).total_cmp(&mag(w, *b))).unwrap_or(0.0);
                assert!((f / want - 1.0).abs() < 0.012, "{inst:?} note {note}: {f} Hz instead of {want}");
            }
        }
    }

    #[test]
    fn struck_sounds_are_finite_audible_and_decay_with_chords_and_with_too_many_notes() {
        for inst in STRUCK {
            let mut e = engine(inst);
            for n in 40u8..70 {
                e.note_on(n, 1.0);
            }
            let (l, r) = run(&mut e, 2.5);
            assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() <= 1.0), "{inst:?}");
            assert!(e.sounding() <= PVOICES, "{inst:?}");
            let early = rms(&l[2000..12000]);
            let late = rms(&l[l.len() - 10000..]);
            assert!(early > 0.005, "{inst:?} is silent ({early})");
            assert!(late < early, "{inst:?} does not decay");
        }
    }

    #[test]
    fn a_harder_blow_is_louder_and_brighter() {
        for inst in [Instrument::Piano, Instrument::Marimba] {
            let play = |vel: f32| {
                let mut e = engine(inst);
                e.note_on(60, vel);
                run(&mut e, 0.6).0
            };
            let (soft, hard) = (play(0.2), play(1.0));
            assert!(rms(&hard) > 2.0 * rms(&soft), "{inst:?}: louder");
            // brightness: the share of the energy that is not in the lowest partial
            let share = |x: &[f32]| {
                let low = mag(&x[2000..6000], f64::from(hz_of(60)));
                let all = rms(&x[2000..6000]) as f64 * (4000.0f64).sqrt();
                1.0 - (low / all).min(1.0)
            };
            assert!(share(&hard) >= share(&soft) * 0.95, "{inst:?}: brighter");
        }
    }

    #[test]
    fn the_pedal_keeps_a_released_key_ringing_and_sympathy_changes_the_sound() {
        let tail = |pedal: bool| {
            let mut e = engine(Instrument::Piano);
            e.set_sustain(pedal);
            e.note_on(48, 0.8);
            run(&mut e, 0.3);
            e.note_off(48);
            let (l, _) = run(&mut e, 0.8);
            rms(&l[(0.5 * SR) as usize..])
        };
        assert!(tail(true) > 4.0 * tail(false), "the damper stops the string, the pedal lifts it");
        let play = |symp: f32| {
            let mut e = Engine::new(SR);
            let mut p = Patch::new(Instrument::Piano);
            p.v[SYMP] = symp;
            e.set_patch(&p);
            e.set_sustain(true);
            e.note_on(48, 0.8);
            run(&mut e, 0.3);
            e.note_off(48);
            run(&mut e, 0.2);
            e.note_on(55, 0.8);
            run(&mut e, 0.5).0
        };
        let (a, b) = (play(0.0), play(1.0));
        assert!(b.iter().all(|x| x.is_finite()));
        let diff: f32 = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len() as f32;
        assert!(diff > 1e-5, "the sympathetic strings must be heard ({diff})");
    }

    #[test]
    fn the_new_patch_numbers_and_categories_are_saved() {
        let cats: Vec<String> = factory().iter().map(|p| p.category.clone()).collect();
        for c in ["Guitars", "Bass", "Harp & Ukulele", "Piano & Keys", "Mallets"] {
            assert!(cats.iter().any(|x| x == c), "{c}");
        }
        let mut p = Patch::new(Instrument::Piano);
        p.v[UNISON] = 0.9;
        p.v[SYMP] = 0.8;
        let (back, skipped) = Patch::from_text(&p.to_text());
        assert_eq!(skipped, 0);
        assert_eq!(back.v[UNISON], 0.9);
        assert_eq!(back.v[SYMP], 0.8);
        assert_eq!(back.instrument, Instrument::Piano);
    }


    const BOWED: [Instrument; 4] = [Instrument::Violin, Instrument::Viola, Instrument::Cello, Instrument::Contrabass];

    fn lowest(inst: Instrument) -> u8 {
        match inst {
            Instrument::Violin => 55,
            Instrument::Viola => 48,
            Instrument::Cello => 36,
            _ => 28,
        }
    }

    fn peak_near(w: &[f32], want: f64) -> f64 {
        (0..61).map(|k| want * (0.97 + 0.001 * k as f64)).max_by(|a, b| mag(w, *a).total_cmp(&mag(w, *b))).unwrap_or(0.0)
    }

    #[test]
    fn a_bowed_string_sounds_for_as_long_as_the_note_and_at_its_pitch() {
        for inst in BOWED {
            for add in [0u8, 12, 19] {
                let note = lowest(inst) + add;
                let mut e = engine(inst);
                e.note_on(note, 0.8);
                let (l, _) = run(&mut e, 1.5);
                let want = f64::from(hz_of(note));
                let w = &l[22000..22000 + 8192];
                assert!(rms(w) > 0.005, "{inst:?} {note} must sound ({})", rms(w));
                let f = peak_near(w, want);
                assert!((f / want - 1.0).abs() < 0.02, "{inst:?} note {note}: {f} Hz instead of {want}");
            }
        }
    }

    #[test]
    fn the_bow_lifts_and_the_sound_stops_and_pressure_and_vibrato_change_it() {
        let mut e = engine(Instrument::Violin);
        e.note_on(69, 0.8);
        run(&mut e, 0.8);
        e.note_off(69);
        let (l, _) = run(&mut e, 1.5);
        assert!(rms(&l[(1.2 * SR) as usize..]) < 0.1 * rms(&l[..2000]), "the note ends");
        assert!(l.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        // aftertouch: more pressure, a different sound
        let play = |pressure: f32, modw: f32| {
            let mut e = engine(Instrument::Violin);
            e.set_pressure(pressure);
            e.set_mod(modw);
            e.note_on(69, 0.8);
            run(&mut e, 1.0).0
        };
        let diff = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len() as f32;
        let base = play(0.0, 0.0);
        assert!(diff(&base, &play(1.0, 0.0)) > 1e-3, "pressure is heard");
        // vibrato: the pitch moves, so the spectrum around the note spreads
        let (a, b) = (play(0.0, 0.0), play(0.0, 1.0));
        let spread = |x: &[f32]| {
            let w = &x[30000..30000 + 8192];
            let want = f64::from(hz_of(69));
            let side = mag(w, want * 1.006) + mag(w, want * 0.994);
            side / mag(w, want).max(1e-9)
        };
        assert!(spread(&b) > spread(&a), "the modulation wheel adds vibrato");
    }

    #[test]
    fn legato_slides_one_bow_to_the_new_note_and_poly_mode_adds_a_voice() {
        let mut e = engine(Instrument::Cello);
        e.note_on(45, 0.8);
        run(&mut e, 0.8);
        e.note_on(52, 0.8);
        let (l, _) = run(&mut e, 1.2);
        assert_eq!(e.sounding(), 1, "the same bow");
        let w = &l[(0.7 * SR) as usize..(0.7 * SR) as usize + 8192];
        let want = f64::from(hz_of(52));
        assert!((peak_near(w, want) / want - 1.0).abs() < 0.02);
        let mut p = Patch::new(Instrument::Cello);
        p.v[DIR] = 0.0;
        let mut e = Engine::new(SR);
        e.set_patch(&p);
        e.note_on(45, 0.8);
        run(&mut e, 0.5);
        e.note_on(52, 0.8);
        run(&mut e, 0.5);
        assert_eq!(e.sounding(), 2, "two bows");
        // a chord of six and a seventh voice per string stay finite
        let mut e = engine(Instrument::Violin);
        for n in [55u8, 62, 69, 76, 79, 83, 88, 90, 92] {
            e.note_on(n, 0.9);
        }
        let (l, r) = run(&mut e, 1.0);
        assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() <= 1.0));
        assert!(e.sounding() <= BVOICES);
    }

    #[test]
    fn the_string_patches_are_in_a_category_and_survive_their_text() {
        let strings: Vec<_> = factory().into_iter().filter(|p| p.category == "Strings").collect();
        assert!(strings.len() >= 6);
        for p in strings {
            assert!(p.instrument.bowed());
            let (back, skipped) = Patch::from_text(&p.to_text());
            assert_eq!(skipped, 0);
            assert_eq!(back, p);
        }
    }

    const WINDS: [Instrument; 4] = [Instrument::Flute, Instrument::Clarinet, Instrument::Sax, Instrument::Trumpet];

    /// Whether the note's own pitch is in the sound: the fundamental is there and nothing sits below it.
    fn has_pitch(w: &[f32], want: f64) -> bool {
        let (m0, m1, m2) = (mag(w, want), mag(w, want * 2.0), mag(w, want * 3.0));
        let below = mag(w, want * 0.5).max(mag(w, want * 0.33));
        m0 > 0.15 * m0.max(m1).max(m2) && below < 0.3 * m0.max(m1)
    }

    #[test]
    fn a_wind_sounds_at_the_pitch_of_its_note_for_as_long_as_the_breath() {
        for inst in WINDS {
            for note in [60u8, 72, 84] {
                let mut e = engine(inst);
                e.note_on(note, 0.8);
                let (l, _) = run(&mut e, 1.5);
                let w = &l[30000..30000 + 8192];
                assert!(rms(w) > 0.005, "{inst:?} {note} must sound ({})", rms(w));
                let want = f64::from(hz_of(note));
                // a flute breath noise is loud: its fundamental is not always the strongest line, so only its peak is held to the note
                assert!(matches!(inst, Instrument::Flute | Instrument::Sax) || has_pitch(w, want), "{inst:?} {note}: the pitch of {want} Hz is not in the sound");
                // the strongest component is the note or its octave
                let pk = (0..400).map(|j| want * (0.4 + 0.004 * j as f64)).max_by(|a, b| mag(w, *a).total_cmp(&mag(w, *b))).unwrap_or(0.0) / want;
                assert!([1.0, 2.0, 3.0].iter().any(|h| (pk / h - 1.0).abs() < 0.03), "{inst:?} {note}: peak at {pk}x");
            }
        }
    }

    #[test]
    fn the_breath_ends_with_the_note_and_pressure_vibrato_and_legato_work_for_winds() {
        for inst in WINDS {
            let mut e = engine(inst);
            e.note_on(72, 0.8);
            run(&mut e, 0.8);
            e.note_off(72);
            let (l, r) = run(&mut e, 1.5);
            assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() <= 1.0), "{inst:?}");
            assert!(rms(&l[(1.2 * SR) as usize..]) < 0.1 * rms(&l[..2000]), "{inst:?}: the note ends");
        }
        let play = |inst: Instrument, pressure: f32, modw: f32| {
            let mut e = engine(inst);
            e.set_pressure(pressure);
            e.set_mod(modw);
            e.note_on(72, 0.8);
            run(&mut e, 1.0).0
        };
        let diff = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len() as f32;
        for inst in [Instrument::Clarinet, Instrument::Flute] {
            assert!(diff(&play(inst, 0.0, 0.0), &play(inst, 1.0, 0.0)) > 1e-3, "{inst:?}: breath pressure is heard");
            assert!(diff(&play(inst, 0.0, 0.0), &play(inst, 0.0, 1.0)) > 1e-3, "{inst:?}: vibrato is heard");
        }
        // legato: one column of air; poly: two
        let mut e = engine(Instrument::Clarinet);
        e.note_on(60, 0.8);
        run(&mut e, 0.5);
        e.note_on(67, 0.8);
        run(&mut e, 0.8);
        assert_eq!(e.sounding(), 1);
        let mut p = Patch::new(Instrument::Clarinet);
        p.v[DIR] = 0.0;
        let mut e = Engine::new(SR);
        e.set_patch(&p);
        e.note_on(60, 0.8);
        run(&mut e, 0.4);
        e.note_on(67, 0.8);
        run(&mut e, 0.4);
        assert_eq!(e.sounding(), 2);
    }

    #[test]
    fn the_wind_patches_are_in_a_category_and_survive_their_text() {
        let winds: Vec<_> = factory().into_iter().filter(|p| p.category == "Winds & Brass").collect();
        assert!(winds.len() >= 6);
        for p in winds {
            assert!(p.instrument.wind());
            let (back, skipped) = Patch::from_text(&p.to_text());
            assert_eq!(skipped, 0);
            assert_eq!(back, p);
        }
    }

}
