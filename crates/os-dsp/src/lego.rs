// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The modular ("Lego") Eros Synth engine. A sound is a [`Graph`] of three columns: sources (oscillators and noise),
//! processors (filters and effects) and modulators (LFOs, envelopes, macros, velocity, key), joined by a flat table of
//! modulation routes. Everything lives in fixed-size arrays, so the whole graph is `Copy`-like plain data: the audio
//! thread never allocates, and a new graph is handed over by copying it into the engine's own box ([`Lego::set_graph`]).
//!
//! Signal flow of one voice: each source writes to a bus (`All` = the main bus, `A`, `B`, or `Direct` to the output);
//! each processor, in column order, reads a bus (`A`, `B` or `Sum` of all three) and either replaces it (`Serial`) or
//! adds its result to the output while leaving the bus alone (`Parallel`); the output is the three buses, the parallel
//! results and the direct sources, under the amplitude envelope. Switching a node off skips its work entirely ("freeze").
//! Written for Eros Studio from the textbook forms; the text form is the `.esynth` file (format 2, [`Graph::to_text`]).

use std::f32::consts::{PI, TAU};

use crate::synth::{midi_hz, osc, Env, Stage, Svf, VOWELS};
pub use crate::synth::{Adsr, Filter, LfoShape, Noise, Wave};

pub const MAX_NODES: usize = 32;
pub const MAX_ROUTES: usize = 128;
pub const UNISON_MAX: usize = 7;
pub const HARMONICS: usize = 16;
pub const VOICES: usize = 16;
pub const MACROS: usize = 8;
/// How many comb filters can sound at once in a voice (a comb needs a delay line).
pub const COMBS: usize = 4;
const COMB_LEN: usize = 2048;
/// Modulation and envelopes are computed every this many samples.
const TICK: usize = 8;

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
pub enum Pin {
    /// The main bus: heard by processors that read `Sum`.
    All,
    A,
    B,
    /// Straight to the output, past every processor.
    Direct,
}
names!(Pin, Pin::All => "all", Pin::A => "a", Pin::B => "b", Pin::Direct => "direct");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chain {
    Serial,
    Parallel,
}
names!(Chain, Chain::Serial => "serial", Chain::Parallel => "parallel");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    A,
    B,
    /// The main bus and both groups together.
    Sum,
}
names!(Input, Input::A => "a", Input::B => "b", Input::Sum => "sum");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Osc,
    Noise,
}
names!(SourceKind, SourceKind::Osc => "osc", SourceKind::Noise => "noise");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcKind {
    Filter,
    Drive,
    Crush,
    Width,
}
names!(ProcKind, ProcKind::Filter => "filter", ProcKind::Drive => "drive", ProcKind::Crush => "crush", ProcKind::Width => "width");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModKind {
    Lfo,
    Env,
    Macro,
    Velocity,
    Key,
}
names!(ModKind, ModKind::Lfo => "lfo", ModKind::Env => "env", ModKind::Macro => "macro", ModKind::Velocity => "velocity", ModKind::Key => "key");


/// The three columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Source,
    Proc,
    Mod,
}

// Modulation destinations (the `param` of a route). Sources:
pub const S_LEVEL: u8 = 0;
pub const S_SEMI: u8 = 1;
pub const S_CENTS: u8 = 2;
pub const S_PW: u8 = 3;
pub const S_DETUNE: u8 = 4;
pub const S_SPREAD: u8 = 5;
pub const S_FM: u8 = 6;
// Processors:
pub const P_MAIN: u8 = 0;
pub const P_RESO: u8 = 1;
pub const P_MIX: u8 = 2;

/// Names of a node's modulation destinations, for the editor.
pub fn param_names(col: Column, kind_is_osc: bool) -> &'static [&'static str] {
    match (col, kind_is_osc) {
        (Column::Source, true) => &["Level", "Semi", "Fine", "Width", "Detune", "Spread", "FM"],
        (Column::Source, false) => &["Level"],
        (Column::Proc, _) => &["Main", "Reso", "Mix"],
        (Column::Mod, _) => &[],
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source {
    pub on: bool,
    pub kind: SourceKind,
    pub out: Pin,
    pub level: f32,
    pub wave: Wave,
    pub semi: f32,
    pub cents: f32,
    pub pw: f32,
    pub unison: u8,
    pub detune: f32,
    pub spread: f32,
    /// The source (an index into the column) whose last output bends this oscillator's phase; -1 for none.
    pub fm_from: i8,
    pub fm_amt: f32,
    pub noise: Noise,
    pub harmonics: [f32; HARMONICS],
}

impl Source {
    pub fn osc() -> Source {
        let mut harmonics = [0.0; HARMONICS];
        harmonics[0] = 1.0;
        Source {
            on: true,
            kind: SourceKind::Osc,
            out: Pin::All,
            level: 0.8,
            wave: Wave::Saw,
            semi: 0.0,
            cents: 0.0,
            pw: 0.5,
            unison: 1,
            detune: 12.0,
            spread: 0.6,
            fm_from: -1,
            fm_amt: 0.0,
            noise: Noise::White,
            harmonics,
        }
    }

    pub fn noise(kind: Noise) -> Source {
        Source { kind: SourceKind::Noise, noise: kind, level: 0.3, ..Source::osc() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Proc {
    pub on: bool,
    pub kind: ProcKind,
    pub chain: Chain,
    pub input: Input,
    /// Dry / wet.
    pub mix: f32,
    /// Filter: cut-off in Hz. Drive: amount 0..1. Crush: bits 2..16. Width: 0..2.
    pub main: f32,
    /// Filter: resonance 0..1. Crush: down-sampling 0..1.
    pub reso: f32,
    /// Filter: the vowel for `Formant`, 0..4.
    pub vowel: u8,
    pub key_track: f32,
    pub filter: Filter,
}

impl Proc {
    pub fn filter(kind: Filter) -> Proc {
        Proc { on: true, kind: ProcKind::Filter, chain: Chain::Serial, input: Input::Sum, mix: 1.0, main: 8000.0, reso: 0.2, vowel: 0, key_track: 0.0, filter: kind }
    }

    pub fn effect(kind: ProcKind) -> Proc {
        let main = match kind {
            ProcKind::Drive => 0.5,
            ProcKind::Crush => 8.0,
            ProcKind::Width => 1.0,
            ProcKind::Filter => 8000.0,
        };
        Proc { kind, main, mix: if kind == ProcKind::Width { 1.0 } else { 0.5 }, ..Proc::filter(Filter::Lp24) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Modulator {
    pub on: bool,
    pub kind: ModKind,
    pub shape: LfoShape,
    /// LFO speed in Hz (when `beats` is 0).
    pub rate: f32,
    /// LFO speed as beats per cycle (tempo sync) when above 0.
    pub beats: f32,
    pub adsr: Adsr,
    /// Which macro (0..8).
    pub index: u8,
}

impl Modulator {
    pub fn lfo() -> Modulator {
        Modulator { on: true, kind: ModKind::Lfo, shape: LfoShape::Sine, rate: 5.0, beats: 0.0, adsr: Adsr { attack: 0.01, decay: 0.3, sustain: 0.0, release: 0.2 }, index: 0 }
    }

    pub fn env() -> Modulator {
        Modulator { kind: ModKind::Env, ..Modulator::lfo() }
    }

    pub fn of(kind: ModKind) -> Modulator {
        Modulator { kind, ..Modulator::lfo() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Route {
    pub on: bool,
    /// An index into the modulator column.
    pub src: u8,
    pub col: Column,
    pub node: u8,
    pub param: u8,
    /// -1..1 of the destination's span.
    pub amount: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Master {
    pub gain: f32,
    pub glide: f32,
    pub amp: Adsr,
    /// 0..1: how hard the output soft clipper works (0 leaves it nearly linear).
    pub softclip: f32,
    /// 1, 2 or 4.
    pub oversample: u8,
    pub dither: bool,
    pub macros: [f32; MACROS],
}

/// The categories of an `.esynth` preset, as the browser files them.
pub const CATEGORIES: [&str; 7] = ["Lead", "Pad / Atmosphere", "Pluck / Mallet", "Keys / Piano / Organ", "Brass / Strings", "Arp / Sequence", "SFX / Texture"];

/// Everything a sound is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub name: String,
    pub category: usize,
    pub sources: [Source; MAX_NODES],
    pub n_src: usize,
    pub procs: [Proc; MAX_NODES],
    pub n_proc: usize,
    pub mods: [Modulator; MAX_NODES],
    pub n_mod: usize,
    pub routes: [Route; MAX_ROUTES],
    pub n_route: usize,
    pub master: Master,
}

impl Default for Graph {
    /// The Init sound: a saw through a 24 dB low-pass.
    fn default() -> Graph {
        Graph::named(String::new())
    }
}

/// An edit of a graph, as the editor sends it (the `EngineCommand` of the lego engine).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    AddSource(Source),
    AddProc(Proc),
    AddMod(Modulator),
    Remove(Column, usize),
    /// Moves a node within its column (`ReorderNode`).
    Move(Column, usize, usize),
    SetSource(usize, Source),
    SetProc(usize, Proc),
    SetMod(usize, Modulator),
    /// Freeze / unfreeze a node (`ToggleFreezeNode`).
    ToggleFreeze(Column, usize),
    /// Adds a modulation route, or changes its amount when the same one exists.
    Connect(Route),
    Disconnect(usize),
    SetMaster(Master),
}

impl Graph {
    pub fn named(name: String) -> Graph {
        let mut g = Graph::empty(name);
        g.sources[0] = Source::osc();
        g.n_src = 1;
        g.procs[0] = Proc::filter(Filter::Lp24);
        g.n_proc = 1;
        g
    }

    /// A graph with no nodes at all.
    pub fn empty(name: String) -> Graph {
        let route = Route { on: false, src: 0, col: Column::Source, node: 0, param: 0, amount: 0.0 };
        Graph {
            name,
            category: 0,
            sources: [Source::osc(); MAX_NODES],
            n_src: 0,
            procs: [Proc::filter(Filter::Lp24); MAX_NODES],
            n_proc: 0,
            mods: [Modulator::lfo(); MAX_NODES],
            n_mod: 0,
            routes: [route; MAX_ROUTES],
            n_route: 0,
            master: Master {
                gain: 0.7,
                glide: 0.0,
                amp: Adsr { attack: 0.005, decay: 0.2, sustain: 0.8, release: 0.2 },
                softclip: 0.3,
                oversample: 1,
                dither: false,
                macros: [0.0; MACROS],
            },
        }
    }

    pub fn count(&self, col: Column) -> usize {
        match col {
            Column::Source => self.n_src,
            Column::Proc => self.n_proc,
            Column::Mod => self.n_mod,
        }
    }

    pub fn routes(&self) -> &[Route] {
        &self.routes[..self.n_route]
    }

    /// Applies an edit; false when it does not fit (a full column, a missing node).
    pub fn apply(&mut self, c: Command) -> bool {
        match c {
            Command::AddSource(s) if self.n_src < MAX_NODES => {
                self.sources[self.n_src] = s;
                self.n_src += 1;
                true
            }
            Command::AddProc(p) if self.n_proc < MAX_NODES => {
                self.procs[self.n_proc] = p;
                self.n_proc += 1;
                true
            }
            Command::AddMod(m) if self.n_mod < MAX_NODES => {
                self.mods[self.n_mod] = m;
                self.n_mod += 1;
                true
            }
            Command::Remove(col, i) if i < self.count(col) => {
                self.remove(col, i);
                true
            }
            Command::Move(col, from, to) if from < self.count(col) && to < self.count(col) => {
                self.reorder(col, from, to);
                true
            }
            Command::SetSource(i, s) if i < self.n_src => {
                self.sources[i] = s;
                true
            }
            Command::SetProc(i, p) if i < self.n_proc => {
                self.procs[i] = p;
                true
            }
            Command::SetMod(i, m) if i < self.n_mod => {
                self.mods[i] = m;
                true
            }
            Command::ToggleFreeze(col, i) if i < self.count(col) => {
                match col {
                    Column::Source => self.sources[i].on = !self.sources[i].on,
                    Column::Proc => self.procs[i].on = !self.procs[i].on,
                    Column::Mod => self.mods[i].on = !self.mods[i].on,
                }
                true
            }
            Command::Connect(r) => {
                if r.src as usize >= self.n_mod || r.col == Column::Mod || r.node as usize >= self.count(r.col) {
                    return false;
                }
                if let Some(e) = self.routes[..self.n_route].iter_mut().find(|e| (e.src, e.col, e.node, e.param) == (r.src, r.col, r.node, r.param)) {
                    e.amount = r.amount;
                    e.on = r.on;
                    return true;
                }
                if self.n_route == MAX_ROUTES {
                    return false;
                }
                self.routes[self.n_route] = r;
                self.n_route += 1;
                true
            }
            Command::Disconnect(i) if i < self.n_route => {
                self.routes.copy_within(i + 1..self.n_route, i);
                self.n_route -= 1;
                true
            }
            Command::SetMaster(m) => {
                self.master = m;
                true
            }
            _ => false,
        }
    }

    fn remove(&mut self, col: Column, i: usize) {
        let n = self.count(col);
        match col {
            Column::Source => {
                self.sources.copy_within(i + 1..n, i);
                self.n_src -= 1;
                // FM links follow the move; one that pointed at the removed source goes.
                for s in &mut self.sources[..self.n_src] {
                    s.fm_from = match s.fm_from {
                        f if f < 0 => f,
                        f if f as usize == i => -1,
                        f if f as usize > i => f - 1,
                        f => f,
                    };
                }
            }
            Column::Proc => {
                self.procs.copy_within(i + 1..n, i);
                self.n_proc -= 1;
            }
            Column::Mod => {
                self.mods.copy_within(i + 1..n, i);
                self.n_mod -= 1;
            }
        }
        // Routes: those to or from the removed node go; the others are renumbered.
        let mut k = 0;
        for j in 0..self.n_route {
            let mut r = self.routes[j];
            let drop = match col {
                Column::Mod => r.src as usize == i,
                c => r.col == c && r.node as usize == i,
            };
            if drop {
                continue;
            }
            match col {
                Column::Mod if r.src as usize > i => r.src -= 1,
                c if c != Column::Mod && r.col == c && r.node as usize > i => r.node -= 1,
                _ => {}
            }
            self.routes[k] = r;
            k += 1;
        }
        self.n_route = k;
    }

    fn reorder(&mut self, col: Column, from: usize, to: usize) {
        if from == to {
            return;
        }
        // The new position of each old index.
        let n = self.count(col);
        let map = |i: usize| -> usize {
            if i == from {
                to
            } else if from < to && i > from && i <= to {
                i - 1
            } else if from > to && i >= to && i < from {
                i + 1
            } else {
                i
            }
        };
        fn rotate<T>(s: &mut [T], from: usize, to: usize) {
            if from < to {
                s[from..=to].rotate_left(1);
            } else {
                s[to..=from].rotate_right(1);
            }
        }
        match col {
            Column::Source => {
                rotate(&mut self.sources[..n], from, to);
                for s in &mut self.sources[..n] {
                    if s.fm_from >= 0 {
                        s.fm_from = map(s.fm_from as usize) as i8;
                    }
                }
            }
            Column::Proc => rotate(&mut self.procs[..n], from, to),
            Column::Mod => rotate(&mut self.mods[..n], from, to),
        }
        for r in &mut self.routes[..self.n_route] {
            match col {
                Column::Mod => r.src = map(r.src as usize) as u8,
                c if r.col == c => r.node = map(r.node as usize) as u8,
                _ => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The `.esynth` text, format 2 (format 1, the fixed Eros Synth patch, is read by converting it)

names!(Column, Column::Source => "source", Column::Proc => "proc", Column::Mod => "mod");

impl Graph {
    /// The `.esynth` text: `key = value` lines, one per node and route.
    pub fn to_text(&self) -> String {
        let mut s = String::from("# Eros Synth preset (.esynth)\nformat = 2\n");
        let mut kv = |k: &str, v: String| s.push_str(&format!("{k} = {v}\n"));
        let b = |x: bool| u8::from(x);
        kv("name", self.name.clone());
        kv("category", CATEGORIES[self.category.min(6)].into());
        let m = &self.master;
        kv("master", format!("{} {} {} {} {} {} {} {} {}", m.gain, m.glide, m.amp.attack, m.amp.decay, m.amp.sustain, m.amp.release, m.softclip, m.oversample, b(m.dither)));
        kv("macros", m.macros.iter().map(|v| format!("{v}")).collect::<Vec<_>>().join(" "));
        for (i, x) in self.sources[..self.n_src].iter().enumerate() {
            kv(
                "source",
                format!(
                    "{} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                    b(x.on), x.kind.name(), x.out.name(), x.level, x.wave.name(), x.semi, x.cents, x.pw, x.unison, x.detune, x.spread, x.fm_from, x.fm_amt, x.noise.name()
                ),
            );
            if x.wave == Wave::Additive {
                kv("harmonics", format!("{i} {}", x.harmonics.iter().map(|h| format!("{h}")).collect::<Vec<_>>().join(" ")));
            }
        }
        for x in &self.procs[..self.n_proc] {
            kv(
                "proc",
                format!("{} {} {} {} {} {} {} {} {} {}", b(x.on), x.kind.name(), x.chain.name(), x.input.name(), x.mix, x.main, x.reso, x.vowel, x.key_track, x.filter.name()),
            );
        }
        for x in &self.mods[..self.n_mod] {
            kv(
                "mod",
                format!("{} {} {} {} {} {} {} {} {} {}", b(x.on), x.kind.name(), x.shape.name(), x.rate, x.beats, x.adsr.attack, x.adsr.decay, x.adsr.sustain, x.adsr.release, x.index),
            );
        }
        for r in self.routes() {
            kv("route", format!("{} {} {} {} {} {}", b(r.on), r.src, r.col.name(), r.node, r.param, r.amount));
        }
        s
    }

    /// Reads `.esynth` text (either format); what it does not say stays as in `Graph::empty`, what it says wrongly is
    /// skipped. The second value is how many lines were skipped.
    pub fn from_text(text: &str) -> (Graph, usize) {
        if text.lines().any(|l| l.trim() == "format = 1") {
            let (p, skipped) = crate::synth::Patch::from_text(text);
            return (Graph::from_patch(&p), skipped);
        }
        let mut g = Graph::empty(String::new());
        let mut skipped = 0;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let Some((k, v)) = line.split_once(" = ") else {
                skipped += 1;
                continue;
            };
            let w: Vec<&str> = v.split_whitespace().collect();
            let ok = match k {
                "format" => true,
                "name" => {
                    g.name = v.to_string();
                    true
                }
                "category" => CATEGORIES.iter().position(|c| *c == v).map(|i| g.category = i).is_some(),
                "master" => g.read_master(&w).is_some(),
                "macros" => {
                    let n: Vec<f32> = w.iter().filter_map(|x| num(x)).collect();
                    n.len() == MACROS && {
                        g.master.macros.copy_from_slice(&n);
                        true
                    }
                }
                "source" => read_source(&w).map(|s| g.apply(Command::AddSource(s))).unwrap_or(false),
                "harmonics" => {
                    let i = w.first().and_then(|x| x.parse::<usize>().ok());
                    let h: Vec<f32> = w.iter().skip(1).filter_map(|x| num(x)).collect();
                    match i {
                        Some(i) if i < g.n_src && h.len() == HARMONICS => {
                            g.sources[i].harmonics.copy_from_slice(&h);
                            true
                        }
                        _ => false,
                    }
                }
                "proc" => read_proc(&w).map(|p| g.apply(Command::AddProc(p))).unwrap_or(false),
                "mod" => read_mod(&w).map(|m| g.apply(Command::AddMod(m))).unwrap_or(false),
                "route" => read_route(&w).map(|r| g.apply(Command::Connect(r))).unwrap_or(false),
                _ => false,
            };
            if !ok {
                skipped += 1;
            }
        }
        g.clamp();
        (g, skipped)
    }

    fn read_master(&mut self, w: &[&str]) -> Option<()> {
        if w.len() != 9 {
            return None;
        }
        let n: Vec<f32> = w.iter().map(|x| num(x)).collect::<Option<_>>()?;
        self.master.gain = n[0];
        self.master.glide = n[1].max(0.0);
        self.master.amp = Adsr { attack: n[2].max(0.0), decay: n[3].max(0.0), sustain: n[4].clamp(0.0, 1.0), release: n[5].max(0.0) };
        self.master.softclip = n[6].clamp(0.0, 1.0);
        self.master.oversample = match n[7] as u8 {
            4 => 4,
            2 => 2,
            _ => 1,
        };
        self.master.dither = n[8] != 0.0;
        Some(())
    }

    /// Puts every value in its range.
    pub fn clamp(&mut self) {
        for s in &mut self.sources[..self.n_src] {
            s.pw = s.pw.clamp(0.05, 0.95);
            s.unison = s.unison.clamp(1, UNISON_MAX as u8);
            if s.fm_from >= self.n_src as i8 {
                s.fm_from = -1;
            }
        }
        for p in &mut self.procs[..self.n_proc] {
            p.vowel = p.vowel.min(4);
            p.mix = p.mix.clamp(0.0, 1.0);
            p.reso = p.reso.clamp(0.0, 1.0);
        }
        let n = self.n_mod;
        for r in &mut self.routes[..self.n_route] {
            r.amount = r.amount.clamp(-1.0, 1.0);
            r.on &= (r.src as usize) < n;
        }
        for m in &mut self.mods[..self.n_mod] {
            m.index = m.index.min(MACROS as u8 - 1);
        }
        self.master.softclip = self.master.softclip.clamp(0.0, 1.0);
    }

    /// The fixed Eros Synth patch as a graph: the same sound, as nodes.
    pub fn from_patch(p: &crate::synth::Patch) -> Graph {
        use crate::synth::LfoDest;
        let mut g = Graph::empty(p.name.clone());
        g.category = p.category;
        let mut o1 = Source::osc();
        (o1.wave, o1.level, o1.semi, o1.cents, o1.pw) = (p.wave1, p.level1, p.semi1, p.cents1, p.pulse_width);
        (o1.unison, o1.detune, o1.spread, o1.harmonics) = (p.unison.clamp(1, UNISON_MAX) as u8, p.detune, p.spread, p.harmonics);
        let mut o2 = Source::osc();
        (o2.wave, o2.level, o2.semi, o2.cents, o2.pw, o2.harmonics) = (p.wave2, p.level2, p.semi2, p.cents2, p.pulse_width, p.harmonics);
        if p.fm > 0.0 {
            // Oscillator 2 only bends oscillator 1 then.
            o1.fm_from = 1;
            o1.fm_amt = p.fm;
            o2.level = 0.0;
        }
        // The harmonic list is kept (and saved) only by an additive wave.
        for o in [&mut o1, &mut o2] {
            if o.wave != Wave::Additive {
                o.harmonics = Source::osc().harmonics;
            }
        }
        g.apply(Command::AddSource(o1));
        g.apply(Command::AddSource(o2));
        if p.noise != Noise::Off && p.noise_level > 0.0 {
            let mut n = Source::noise(p.noise);
            n.level = p.noise_level;
            g.apply(Command::AddSource(n));
        }
        let mut f = Proc::filter(p.filter);
        (f.main, f.reso, f.vowel, f.key_track) = (p.cutoff, p.resonance, p.vowel.min(4) as u8, p.key_track);
        g.apply(Command::AddProc(f));
        let mut env = Modulator::env();
        env.adsr = p.fenv;
        g.apply(Command::AddMod(env));
        let mut lfo = Modulator::lfo();
        (lfo.shape, lfo.rate) = (p.lfo_shape, p.lfo_rate);
        g.apply(Command::AddMod(lfo));
        let route = |src: u8, col: Column, node: u8, param: u8, amount: f32| Route { on: true, src, col, node, param, amount };
        if p.env_amount != 0.0 {
            g.apply(Command::Connect(route(0, Column::Proc, 0, P_MAIN, p.env_amount / 6.0)));
        }
        if p.lfo_depth > 0.0 {
            let d = p.lfo_depth;
            for i in 0..2u8 {
                match p.lfo_dest {
                    LfoDest::Pitch => drop(g.apply(Command::Connect(route(1, Column::Source, i, S_SEMI, (d / 24.0).min(1.0))))),
                    LfoDest::Amp => drop(g.apply(Command::Connect(route(1, Column::Source, i, S_LEVEL, (-0.5 * d).max(-1.0))))),
                    LfoDest::PulseWidth => drop(g.apply(Command::Connect(route(1, Column::Source, i, S_PW, d.min(1.0))))),
                    LfoDest::Cutoff => {
                        if i == 0 {
                            g.apply(Command::Connect(route(1, Column::Proc, 0, P_MAIN, (d / 3.0).min(1.0))));
                        }
                    }
                }
            }
        }
        g.master.gain = p.gain;
        g.master.glide = p.glide;
        g.master.amp = p.amp;
        g.clamp();
        g
    }
}

fn num(x: &str) -> Option<f32> {
    x.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn flag(x: &str) -> Option<bool> {
    Some(x != "0")
}

fn read_source(w: &[&str]) -> Option<Source> {
    if w.len() != 14 {
        return None;
    }
    Some(Source {
        on: flag(w[0])?,
        kind: SourceKind::of(w[1])?,
        out: Pin::of(w[2])?,
        level: num(w[3])?,
        wave: Wave::of(w[4])?,
        semi: num(w[5])?,
        cents: num(w[6])?,
        pw: num(w[7])?,
        unison: w[8].parse().ok()?,
        detune: num(w[9])?,
        spread: num(w[10])?,
        fm_from: w[11].parse().ok()?,
        fm_amt: num(w[12])?,
        noise: Noise::of(w[13])?,
        harmonics: Source::osc().harmonics,
    })
}

fn read_proc(w: &[&str]) -> Option<Proc> {
    if w.len() != 10 {
        return None;
    }
    Some(Proc {
        on: flag(w[0])?,
        kind: ProcKind::of(w[1])?,
        chain: Chain::of(w[2])?,
        input: Input::of(w[3])?,
        mix: num(w[4])?,
        main: num(w[5])?,
        reso: num(w[6])?,
        vowel: w[7].parse().ok()?,
        key_track: num(w[8])?,
        filter: Filter::of(w[9])?,
    })
}

fn read_mod(w: &[&str]) -> Option<Modulator> {
    if w.len() != 10 {
        return None;
    }
    Some(Modulator {
        on: flag(w[0])?,
        kind: ModKind::of(w[1])?,
        shape: LfoShape::of(w[2])?,
        rate: num(w[3])?,
        beats: num(w[4])?,
        adsr: Adsr { attack: num(w[5])?.max(0.0), decay: num(w[6])?.max(0.0), sustain: num(w[7])?.clamp(0.0, 1.0), release: num(w[8])?.max(0.0) },
        index: w[9].parse().ok()?,
    })
}

fn read_route(w: &[&str]) -> Option<Route> {
    if w.len() != 6 {
        return None;
    }
    Some(Route { on: flag(w[0])?, src: w[1].parse().ok()?, col: Column::of(w[2])?, node: w[3].parse().ok()?, param: w[4].parse().ok()?, amount: num(w[5])? })
}

// ---------------------------------------------------------------------------------------------------------------
// The engine

#[derive(Clone, Copy)]
struct SrcState {
    ph: [f32; UNISON_MAX],
    /// The raw (before the level) mono output of the last sample, which another oscillator can bend its phase by.
    last: f32,
    pink: [f32; 7],
}

#[derive(Clone, Copy)]
struct ProcState {
    f: [Svf; 4],
    formant: [Svf; 3],
    hold: [f32; 2],
    count: f32,
}

#[derive(Clone, Copy)]
struct ModState {
    env: Env,
    phase: f32,
    hold: f32,
    value: f32,
}

#[derive(Clone, Copy)]
struct Comb {
    buf: [f32; COMB_LEN],
    pos: usize,
    lp: f32,
}

struct Voice {
    key: u8,
    vel: f32,
    gate: bool,
    age: u64,
    freq: f32,
    target: f32,
    amp: Env,
    src: [SrcState; MAX_NODES],
    procs: [ProcState; MAX_NODES],
    md: [ModState; MAX_NODES],
    combs: [Comb; COMBS],
    acc_src: [[f32; 7]; MAX_NODES],
    acc_proc: [[f32; 3]; MAX_NODES],
    /// Samples until the next control tick.
    tick: usize,
    rng: u32,
}

impl Voice {
    fn new() -> Box<Voice> {
        Box::new(Voice {
            key: 0,
            vel: 0.0,
            gate: false,
            age: 0,
            freq: 440.0,
            target: 440.0,
            amp: Env::OFF,
            src: [SrcState { ph: [0.0; UNISON_MAX], last: 0.0, pink: [0.0; 7] }; MAX_NODES],
            procs: [ProcState { f: [Svf::default(); 4], formant: [Svf::default(); 3], hold: [0.0; 2], count: 0.0 }; MAX_NODES],
            md: [ModState { env: Env::OFF, phase: 0.0, hold: 0.0, value: 0.0 }; MAX_NODES],
            combs: [Comb { buf: [0.0; COMB_LEN], pos: 0, lp: 0.0 }; COMBS],
            acc_src: [[0.0; 7]; MAX_NODES],
            acc_proc: [[0.0; 3]; MAX_NODES],
            tick: 0,
            rng: 0x2545_F491,
        })
    }

    fn active(&self) -> bool {
        self.amp.stage != Stage::Idle
    }

    fn white(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// A 31-tap half-band FIR (windowed sinc), the filter of the 2x oversampling stages.
#[derive(Clone, Copy)]
struct Fir {
    hist: [f32; TAPS],
    pos: usize,
}

/// Taps of the half-band FIR.
const TAPS: usize = 31;

/// sin(pi n / 2) / (pi n) under a Hann window, n = -15..=15, scaled to unit gain at DC.
fn half_band() -> [f32; TAPS] {
    let mut h = [0.0; TAPS];
    let mut sum = 0.0;
    for (i, t) in h.iter_mut().enumerate() {
        let n = i as f32 - 15.0;
        let sinc = if n == 0.0 { 0.5 } else { (PI * n / 2.0).sin() / (PI * n) };
        let w = 0.5 + 0.5 * (PI * n / 16.0).cos();
        *t = sinc * w;
        sum += *t;
    }
    for t in &mut h {
        *t /= sum;
    }
    h
}

impl Fir {
    fn new() -> Fir {
        Fir { hist: [0.0; TAPS], pos: 0 }
    }

    fn push(&mut self, x: f32, h: &[f32; TAPS]) -> f32 {
        self.hist[self.pos] = x;
        let mut acc = 0.0;
        for (k, t) in h.iter().enumerate() {
            acc += t * self.hist[(self.pos + TAPS - k) % TAPS];
        }
        self.pos = (self.pos + 1) % TAPS;
        acc
    }
}

/// One 2x oversampling stage: up, run `f` on both samples, down.
#[derive(Clone, Copy)]
struct Over2 {
    up: Fir,
    down: Fir,
}

impl Over2 {
    fn new() -> Over2 {
        Over2 { up: Fir::new(), down: Fir::new() }
    }

    fn run(&mut self, x: f32, h: &[f32; TAPS], f: &mut impl FnMut(f32) -> f32) -> f32 {
        let u0 = self.up.push(x * 2.0, h);
        let u1 = self.up.push(0.0, h);
        let (y0, y1) = (f(u0), f(u1));
        self.down.push(y0, h);
        self.down.push(y1, h)
    }
}

/// The modular synth engine: a graph and sixteen voices.
pub struct Lego {
    rate: f32,
    bpm: f32,
    pub graph: Box<Graph>,
    voices: Vec<Box<Voice>>,
    counter: u64,
    last_freq: f32,
    /// Per channel: the outer and the inner stage.
    over: [[Over2; 2]; 2],
    half: [f32; TAPS],
    dither: u32,
}

pub(crate) fn lfo_value(shape: LfoShape, t: f32, hold: f32) -> f32 {
    match shape {
        LfoShape::Sine => (t * TAU).sin(),
        LfoShape::Triangle => 4.0 * (t - 0.5).abs() - 1.0,
        LfoShape::Saw => 2.0 * t - 1.0,
        LfoShape::Square => {
            if t < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        LfoShape::Random => hold,
    }
}

impl Lego {
    pub fn new(rate: f32) -> Lego {
        Lego {
            rate: rate.max(8000.0),
            bpm: 120.0,
            graph: Box::new(Graph::default()),
            voices: (0..VOICES).map(|_| Voice::new()).collect(),
            counter: 0,
            last_freq: 440.0,
            over: [[Over2::new(); 2]; 2],
            half: half_band(),
            dither: 0x9E37_79B9,
        }
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.max(8000.0);
    }

    /// The host's tempo, for LFOs that run in beats.
    pub fn set_tempo(&mut self, bpm: f32) {
        if bpm.is_finite() && bpm > 20.0 {
            self.bpm = bpm.min(400.0);
        }
    }

    /// Takes `g` as the sound (copied into the engine's own box: no allocation, the sounding notes go on).
    pub fn set_graph(&mut self, g: &Graph) {
        // Field by field, the name apart: copying a `String` could allocate.
        let d = &mut *self.graph;
        d.category = g.category;
        d.sources = g.sources;
        d.n_src = g.n_src;
        d.procs = g.procs;
        d.n_proc = g.n_proc;
        d.mods = g.mods;
        d.n_mod = g.n_mod;
        d.routes = g.routes;
        d.n_route = g.n_route;
        d.master = g.master;
    }

    /// Swaps the engine's graph with `other`: the hand-over from an editor that keeps a spare box.
    pub fn swap_graph(&mut self, other: &mut Box<Graph>) {
        std::mem::swap(&mut self.graph, other);
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.active()).count()
    }

    pub fn all_off(&mut self) {
        for v in &mut self.voices {
            v.amp = Env::OFF;
            v.gate = false;
        }
    }

    pub fn note_on(&mut self, key: u8, vel: f32) {
        self.counter += 1;
        let i = self
            .voices
            .iter()
            .position(|v| !v.active())
            .or_else(|| self.voices.iter().enumerate().min_by_key(|(_, v)| v.age).map(|(i, _)| i))
            .unwrap_or(0);
        let hz = midi_hz(f32::from(key));
        let start = if self.graph.master.glide > 0.0 { self.last_freq } else { hz };
        self.last_freq = hz;
        let v = &mut self.voices[i];
        v.key = key;
        v.vel = vel.clamp(0.0, 1.0);
        v.gate = true;
        v.age = self.counter;
        v.freq = start;
        v.target = hz;
        v.amp = Env { stage: Stage::Attack, v: 0.0 };
        v.tick = 0;
        for s in &mut v.src {
            *s = SrcState { ph: [0.0; UNISON_MAX], last: 0.0, pink: [0.0; 7] };
        }
        for p in &mut v.procs {
            *p = ProcState { f: [Svf::default(); 4], formant: [Svf::default(); 3], hold: [0.0; 2], count: 0.0 };
        }
        for m in &mut v.md {
            *m = ModState { env: Env { stage: Stage::Attack, v: 0.0 }, phase: 0.0, hold: 0.0, value: 0.0 };
        }
        for c in &mut v.combs {
            c.buf.fill(0.0);
            c.pos = 0;
            c.lp = 0.0;
        }
    }

    pub fn note_off(&mut self, key: u8) {
        for v in &mut self.voices {
            if v.active() && v.gate && v.key == key {
                v.gate = false;
                v.amp.stage = Stage::Release;
                for m in &mut v.md {
                    if m.env.stage != Stage::Idle {
                        m.env.stage = Stage::Release;
                    }
                }
            }
        }
    }

    /// Adds `l.len()` frames of sound to `l` and `r`.
    pub fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        let mut at = 0;
        while at < n {
            let len = (n - at).min(256);
            let (mut sl, mut sr) = ([0.0f32; 256], [0.0f32; 256]);
            let g: &Graph = &self.graph;
            for v in &mut self.voices {
                if v.active() {
                    render_voice(v, g, self.rate, self.bpm, &mut sl[..len], &mut sr[..len]);
                }
            }
            // The output stage: gain, the soft clipper (oversampled when asked) and dither.
            let m = g.master;
            let drive = 1.0 + 1.5 * m.softclip;
            let inv = 1.0 / drive;
            let mut clip = |x: f32| (x * drive).tanh() * inv;
            for i in 0..len {
                let mut out = [sl[i] * m.gain, sr[i] * m.gain];
                for (ch, o) in out.iter_mut().enumerate() {
                    *o = match m.oversample {
                        4 => {
                            let [outer, inner] = &mut self.over[ch];
                            let h = &self.half;
                            outer.run(*o, h, &mut |u| inner.run(u, h, &mut clip))
                        }
                        2 => self.over[ch][0].run(*o, &self.half, &mut clip),
                        _ => clip(*o),
                    };
                }
                if m.dither {
                    let mut tpdf = || {
                        self.dither ^= self.dither << 13;
                        self.dither ^= self.dither >> 17;
                        self.dither ^= self.dither << 5;
                        self.dither as f32 / u32::MAX as f32
                    };
                    let d = (tpdf() - tpdf()) / 32768.0;
                    out[0] += d;
                    out[1] += d;
                }
                l[at + i] += out[0];
                r[at + i] += out[1];
            }
            at += len;
        }
    }
}

/// One tick of control: the modulators' values and what the routes add to the nodes' parameters.
fn control_tick(v: &mut Voice, g: &Graph, rate: f32, bpm: f32) {
    let dt = TICK as f32 / rate;
    let mut wrapped = [false; MAX_NODES];
    for i in 0..g.n_mod {
        let m = &g.mods[i];
        let value = if !m.on {
            0.0
        } else {
            match m.kind {
                ModKind::Lfo => {
                    let hz = if m.beats > 0.0 { bpm / 60.0 / m.beats } else { m.rate };
                    let st = &mut v.md[i];
                    st.phase += hz * dt;
                    if st.phase >= 1.0 {
                        st.phase -= st.phase.floor();
                        wrapped[i] = true;
                    }
                    lfo_value(m.shape, st.phase, st.hold)
                }
                ModKind::Env => v.md[i].env.step(&m.adsr, rate / TICK as f32),
                ModKind::Macro => g.master.macros[m.index as usize % MACROS],
                ModKind::Velocity => v.vel,
                ModKind::Key => ((f32::from(v.key) - 60.0) / 24.0).clamp(-1.0, 1.0),
            }
        };
        v.md[i].value = value;
    }
    // A fresh random value for each LFO that started a new cycle.
    for i in 0..g.n_mod {
        if wrapped[i] {
            v.md[i].hold = v.white();
        }
    }
    for a in &mut v.acc_src[..g.n_src] {
        *a = [0.0; 7];
    }
    for a in &mut v.acc_proc[..g.n_proc] {
        *a = [0.0; 3];
    }
    for r in g.routes() {
        if !r.on || r.src as usize >= g.n_mod {
            continue;
        }
        let x = v.md[r.src as usize].value * r.amount;
        match r.col {
            Column::Source if (r.node as usize) < g.n_src && (r.param as usize) < 7 => v.acc_src[r.node as usize][r.param as usize] += x,
            Column::Proc if (r.node as usize) < g.n_proc && (r.param as usize) < 3 => v.acc_proc[r.node as usize][r.param as usize] += x,
            _ => {}
        }
    }
}

fn render_voice(v: &mut Voice, g: &Graph, rate: f32, bpm: f32, out_l: &mut [f32], out_r: &mut [f32]) {
    let inv_rate = 1.0 / rate;
    let glide_k = if g.master.glide > 0.0 { 1.0 - (-1.0 / (g.master.glide * rate)).exp() } else { 1.0 };
    for i in 0..out_l.len() {
        if v.tick == 0 {
            control_tick(v, g, rate, bpm);
            v.tick = TICK;
        }
        v.tick -= 1;
        v.freq += (v.target - v.freq) * glide_k;
        let env = v.amp.step(&g.master.amp, rate);
        if v.amp.stage == Stage::Idle {
            return;
        }
        let (mut main, mut a, mut b, mut direct, mut par) = ([0.0f32; 2], [0.0f32; 2], [0.0f32; 2], [0.0f32; 2], [0.0f32; 2]);
        // Column 1: the sources.
        for si in 0..g.n_src {
            let s = &g.sources[si];
            if !s.on {
                v.src[si].last = 0.0;
                continue;
            }
            let acc = v.acc_src[si];
            let level = (s.level + acc[S_LEVEL as usize]).clamp(0.0, 2.0);
            let (xl, xr);
            match s.kind {
                SourceKind::Osc => {
                    let semi = s.semi + acc[S_SEMI as usize] * 24.0 + (s.cents + acc[S_CENTS as usize] * 100.0) / 100.0;
                    let pw = (s.pw + acc[S_PW as usize] * 0.4).clamp(0.05, 0.95);
                    let detune = (s.detune + acc[S_DETUNE as usize] * 50.0).max(0.0);
                    let spread = (s.spread + acc[S_SPREAD as usize]).clamp(0.0, 1.0);
                    let fm = s.fm_amt + acc[S_FM as usize] * 4.0;
                    let bend = if s.fm_from >= 0 && fm != 0.0 { v.src[s.fm_from as usize].last * fm * 0.25 } else { 0.0 };
                    let f = v.freq * (semi / 12.0).exp2();
                    let uni = (s.unison as usize).clamp(1, UNISON_MAX);
                    let unorm = 1.0 / (uni as f32).sqrt();
                    let (mut ol, mut or, mut mono) = (0.0, 0.0, 0.0);
                    let st = &mut v.src[si];
                    for u in 0..uni {
                        let off = if uni == 1 { 0.0 } else { (u as f32 / (uni - 1) as f32) * 2.0 - 1.0 };
                        let ff = f * (off * detune / 1200.0).exp2();
                        let dt = (ff * inv_rate).min(0.45);
                        st.ph[u] = (st.ph[u] + dt).fract();
                        let ph = if bend != 0.0 { (st.ph[u] + bend).rem_euclid(1.0) } else { st.ph[u] };
                        let x = osc(s.wave, ph, dt, pw, &s.harmonics);
                        let pan = 0.5 + 0.5 * off * spread;
                        ol += x * (1.0 - pan).sqrt() * 1.414;
                        or += x * pan.sqrt() * 1.414;
                        mono += x;
                    }
                    st.last = mono * unorm;
                    (xl, xr) = (ol * unorm * level, or * unorm * level);
                }
                SourceKind::Noise => {
                    let w = v.white();
                    let st = &mut v.src[si];
                    let x = match s.noise {
                        Noise::Off => 0.0,
                        Noise::White => w,
                        Noise::Pink => {
                            let b = &mut st.pink;
                            b[0] = 0.99886 * b[0] + w * 0.0555179;
                            b[1] = 0.99332 * b[1] + w * 0.0750759;
                            b[2] = 0.96900 * b[2] + w * 0.153852;
                            b[3] = 0.86650 * b[3] + w * 0.3104856;
                            b[4] = 0.55000 * b[4] + w * 0.5329522;
                            b[5] = -0.7616 * b[5] - w * 0.0168980;
                            let x = (b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + w * 0.5362) * 0.11;
                            b[6] = w * 0.115926;
                            x
                        }
                        Noise::Crushed => (w * 4.0).round() / 4.0,
                    };
                    st.last = x;
                    (xl, xr) = (x * level, x * level);
                }
            }
            let bus = match s.out {
                Pin::All => &mut main,
                Pin::A => &mut a,
                Pin::B => &mut b,
                Pin::Direct => &mut direct,
            };
            bus[0] += xl;
            bus[1] += xr;
        }
        // Column 2: the processors, in order.
        let mut comb_slot = 0;
        for pi in 0..g.n_proc {
            let p = &g.procs[pi];
            let comb_here = p.kind == ProcKind::Filter && p.filter == Filter::Comb;
            let slot = comb_slot;
            if comb_here {
                comb_slot += 1;
            }
            if !p.on {
                continue;
            }
            let x = match p.input {
                Input::A => a,
                Input::B => b,
                Input::Sum => [main[0] + a[0] + b[0], main[1] + a[1] + b[1]],
            };
            let acc = v.acc_proc[pi];
            let y = process(v, p, pi, acc, x, slot, rate);
            let mix = (p.mix + acc[P_MIX as usize]).clamp(0.0, 1.0);
            match p.chain {
                Chain::Parallel => {
                    par[0] += y[0] * mix;
                    par[1] += y[1] * mix;
                }
                Chain::Serial => {
                    let out = [x[0] + (y[0] - x[0]) * mix, x[1] + (y[1] - x[1]) * mix];
                    match p.input {
                        Input::A => a = out,
                        Input::B => b = out,
                        Input::Sum => {
                            main = out;
                            a = [0.0; 2];
                            b = [0.0; 2];
                        }
                    }
                }
            }
        }
        let k = env * v.vel;
        out_l[i] += (main[0] + a[0] + b[0] + par[0] + direct[0]) * k;
        out_r[i] += (main[1] + a[1] + b[1] + par[1] + direct[1]) * k;
    }
}

/// What one processor makes of a stereo sample.
fn process(v: &mut Voice, p: &Proc, pi: usize, acc: [f32; 3], x: [f32; 2], slot: usize, rate: f32) -> [f32; 2] {
    match p.kind {
        ProcKind::Filter => {
            let oct = acc[P_MAIN as usize] * 6.0 + p.key_track * (f32::from(v.key) - 60.0) / 12.0;
            let cut = (p.main * oct.exp2()).clamp(20.0, rate * 0.45);
            let reso = (p.reso + acc[P_RESO as usize]).clamp(0.0, 0.98);
            let k = 2.0 * (1.0 - reso).max(0.02);
            let g = (PI * cut / rate).tan();
            let st = &mut v.procs[pi];
            let run = |x: f32, f: &mut [Svf]| -> f32 {
                match p.filter {
                    Filter::Lp12 => f[0].run(x, g, k).lp,
                    Filter::Lp24 => {
                        let y = f[0].run(x, g, k).lp;
                        f[1].run(y, g, k).lp
                    }
                    Filter::Hp12 => f[0].run(x, g, k).hp,
                    Filter::Hp24 => {
                        let y = f[0].run(x, g, k).hp;
                        f[1].run(y, g, k).hp
                    }
                    Filter::Band => f[0].run(x, g, k).bp * k,
                    Filter::Notch => {
                        let o = f[0].run(x, g, k);
                        o.lp + o.hp
                    }
                    Filter::Comb | Filter::Formant => x,
                }
            };
            match p.filter {
                Filter::Comb => {
                    let Some(c) = v.combs.get_mut(slot) else { return x };
                    let len = (rate / v.freq).clamp(2.0, (COMB_LEN - 1) as f32) as usize;
                    let rd = (c.pos + COMB_LEN - len) % COMB_LEN;
                    let delayed = c.buf[rd];
                    let bright = (p.main / 20000.0).clamp(0.05, 1.0);
                    c.lp += (delayed - c.lp) * bright;
                    let fb = 0.9 + 0.099 * reso;
                    c.buf[c.pos] = c.lp * fb + (x[0] + x[1]) * 0.5 * 0.05;
                    c.pos = (c.pos + 1) % COMB_LEN;
                    [delayed * 4.0, delayed * 4.0]
                }
                Filter::Formant => {
                    let vow = &VOWELS[(p.vowel as usize).min(4)];
                    let m = (x[0] + x[1]) * 0.5;
                    let mut y = 0.0;
                    for (j, (fq, amp)) in vow.iter().enumerate() {
                        let gg = (PI * fq / rate).tan();
                        y += st.formant[j].run(m, gg, 0.15).bp * 0.15 * amp * 4.0;
                    }
                    [y, y]
                }
                _ => {
                    let (fl, fr) = st.f.split_at_mut(2);
                    [run(x[0], fl), run(x[1], fr)]
                }
            }
        }
        ProcKind::Drive => {
            let amt = (p.main + acc[P_MAIN as usize]).clamp(0.0, 1.0);
            let pre = 1.0 + 20.0 * amt;
            let post = 1.0 / (1.0 + amt * 1.5);
            [(x[0] * pre).tanh() * post, (x[1] * pre).tanh() * post]
        }
        ProcKind::Crush => {
            let bits = (p.main + acc[P_MAIN as usize] * 8.0).clamp(2.0, 16.0);
            let q = (bits - 1.0).exp2();
            let factor = 1.0 + (p.reso + acc[P_RESO as usize]).clamp(0.0, 1.0) * 31.0;
            let st = &mut v.procs[pi];
            st.count += 1.0;
            if st.count >= factor {
                st.count -= factor;
                st.hold = [(x[0] * q).round() / q, (x[1] * q).round() / q];
            }
            st.hold
        }
        ProcKind::Width => {
            let w = (p.main + acc[P_MAIN as usize]).clamp(0.0, 2.0);
            let (m, s) = ((x[0] + x[1]) * 0.5, (x[0] - x[1]) * 0.5 * w);
            [m + s, m - s]
        }
    }
}

/// The presets Eros Synth ships with: the fixed-patch ones as graphs, and some that use the modular parts.
pub fn factory() -> Vec<Graph> {
    let mut v: Vec<Graph> = crate::synth::factory().iter().map(Graph::from_patch).collect();
    let route = |src: u8, col: Column, node: u8, param: u8, amount: f32| Route { on: true, src, col, node, param, amount };
    // A wide pad: two detuned saws, a width stage in parallel and a slow LFO on the filter.
    let mut g = Graph::empty("Lego Wide Pad".into());
    g.category = 1;
    let mut a = Source::osc();
    (a.unison, a.detune, a.spread, a.level) = (5, 18.0, 0.9, 0.5);
    let mut b = Source::osc();
    (b.wave, b.semi, b.level, b.cents) = (Wave::Pulse, 12.0, 0.25, 7.0);
    g.apply(Command::AddSource(a));
    g.apply(Command::AddSource(b));
    g.apply(Command::AddProc(Proc { main: 1800.0, reso: 0.25, ..Proc::filter(Filter::Lp24) }));
    g.apply(Command::AddProc(Proc { chain: Chain::Parallel, mix: 0.6, main: 1.6, ..Proc::effect(ProcKind::Width) }));
    let mut lfo = Modulator::lfo();
    (lfo.rate, lfo.shape) = (0.25, LfoShape::Triangle);
    g.apply(Command::AddMod(lfo));
    g.apply(Command::Connect(route(0, Column::Proc, 0, P_MAIN, 0.35)));
    g.master.amp = Adsr { attack: 0.6, decay: 0.8, sustain: 0.85, release: 1.2 };
    v.push(g);
    // A pluck: an envelope closes the filter, a parallel bit crusher adds grit, the macro sets how much.
    let mut g = Graph::empty("Lego Crush Pluck".into());
    g.category = 2;
    let mut a = Source::osc();
    a.wave = Wave::Pulse;
    g.apply(Command::AddSource(a));
    g.apply(Command::AddProc(Proc { main: 400.0, reso: 0.4, ..Proc::filter(Filter::Lp24) }));
    g.apply(Command::AddProc(Proc { chain: Chain::Parallel, mix: 0.0, main: 6.0, reso: 0.3, ..Proc::effect(ProcKind::Crush) }));
    let mut env = Modulator::env();
    env.adsr = Adsr { attack: 0.0, decay: 0.18, sustain: 0.0, release: 0.1 };
    g.apply(Command::AddMod(env));
    g.apply(Command::AddMod(Modulator::of(ModKind::Macro)));
    g.apply(Command::Connect(route(0, Column::Proc, 0, P_MAIN, 0.7)));
    g.apply(Command::Connect(route(1, Column::Proc, 1, P_MIX, 0.8)));
    g.master.amp = Adsr { attack: 0.0, decay: 0.3, sustain: 0.0, release: 0.1 };
    v.push(g);
    // An FM bell: a sine bent by a second sine an octave and a fifth up, which dies away faster.
    let mut g = Graph::empty("Lego FM Bell".into());
    g.category = 2;
    let mut car = Source::osc();
    (car.wave, car.fm_from, car.fm_amt, car.level) = (Wave::Sine, 1, 2.0, 0.6);
    let mut m = Source::osc();
    (m.wave, m.semi, m.level) = (Wave::Sine, 19.0, 0.0);
    g.apply(Command::AddSource(car));
    g.apply(Command::AddSource(m));
    let mut env = Modulator::env();
    env.adsr = Adsr { attack: 0.0, decay: 0.8, sustain: 0.0, release: 0.3 };
    g.apply(Command::AddMod(env));
    g.apply(Command::Connect(route(0, Column::Source, 0, S_FM, 0.5)));
    g.master.amp = Adsr { attack: 0.0, decay: 2.5, sustain: 0.0, release: 0.5 };
    v.push(g);
    // A noise sweep: filtered noise straight in a band-pass, the LFO moving it, plus a direct sine.
    let mut g = Graph::empty("Lego Noise Sweep".into());
    g.category = 6;
    let mut n = Source::noise(Noise::Pink);
    n.level = 0.7;
    g.apply(Command::AddSource(n));
    let mut sine = Source::osc();
    (sine.wave, sine.out, sine.level) = (Wave::Sine, Pin::Direct, 0.2);
    g.apply(Command::AddSource(sine));
    g.apply(Command::AddProc(Proc { main: 600.0, reso: 0.8, ..Proc::filter(Filter::Band) }));
    let mut lfo = Modulator::lfo();
    (lfo.rate, lfo.shape) = (0.4, LfoShape::Sine);
    g.apply(Command::AddMod(lfo));
    g.apply(Command::Connect(route(0, Column::Proc, 0, P_MAIN, 0.6)));
    g.master.amp = Adsr { attack: 0.8, decay: 0.5, sustain: 0.8, release: 1.5 };
    v.push(g);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;

    fn run(e: &mut Lego, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        for (cl, cr) in l.chunks_mut(300).zip(r.chunks_mut(300)) {
            e.render(cl, cr);
        }
        (l, r)
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    fn hz(x: &[f32]) -> f32 {
        x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32 * RATE / x.len() as f32
    }

    /// What is left above a few hundred Hz.
    fn highs(x: &[f32]) -> f32 {
        let mut lp = 0.0;
        let hp: Vec<f32> = x.iter().map(|v| { lp += 0.1 * (v - lp); v - lp }).collect();
        rms(&hp[hp.len() / 4..])
    }

    fn engine(g: Graph) -> Lego {
        let mut e = Lego::new(RATE);
        e.set_graph(&g);
        e
    }

    /// A sustained saw with no filter, the starting point of the routing tests.
    fn plain() -> Graph {
        let mut g = Graph::empty(String::new());
        g.master.amp = Adsr { attack: 0.0, decay: 1.0, sustain: 1.0, release: 0.05 };
        g.master.softclip = 0.0;
        g.apply(Command::AddSource(Source::osc()));
        g
    }

    fn lp(cut: f32, chain: Chain, input: Input) -> Proc {
        Proc { chain, input, main: cut, reso: 0.0, ..Proc::filter(Filter::Lp24) }
    }

    #[test]
    fn the_init_graph_plays_the_note() {
        let mut g = Graph::default();
        g.master.amp = Adsr { attack: 0.0, decay: 1.0, sustain: 1.0, release: 0.05 };
        let mut e = engine(g);
        e.note_on(57, 1.0); // A3, 220 Hz
        let (l, r) = run(&mut e, 24000);
        assert!((hz(&l[4800..]) - 220.0).abs() < 6.0, "{}", hz(&l[4800..]));
        assert!(rms(&l) > 0.05 && rms(&r) > 0.05);
    }

    #[test]
    fn serial_parallel_and_direct_route_the_signal_as_named() {
        let mut dry = plain();
        let mut e = engine(dry.clone());
        e.note_on(48, 1.0);
        let h_dry = highs(&run(&mut e, 24000).0);
        // Serial: the filter takes the highs out of the main bus.
        dry.apply(Command::AddProc(lp(150.0, Chain::Serial, Input::Sum)));
        let serial = dry.clone();
        let mut e = engine(serial);
        e.note_on(48, 1.0);
        assert!(highs(&run(&mut e, 24000).0) < h_dry * 0.2, "serial darkens");
        // Parallel: the dry signal stays, the filtered copy is added.
        let mut par = plain();
        par.apply(Command::AddProc(lp(150.0, Chain::Parallel, Input::Sum)));
        let mut e = engine(par);
        e.note_on(48, 1.0);
        assert!(highs(&run(&mut e, 24000).0) > h_dry * 0.9, "parallel keeps the highs");
        // Direct: the source goes past the filter.
        let mut direct = plain();
        direct.sources[0].out = Pin::Direct;
        direct.apply(Command::AddProc(lp(150.0, Chain::Serial, Input::Sum)));
        let mut e = engine(direct);
        e.note_on(48, 1.0);
        assert!(highs(&run(&mut e, 24000).0) > h_dry * 0.9, "direct skips the filter");
        // Group B is not seen by a filter that reads group A.
        let mut b = plain();
        b.sources[0].out = Pin::B;
        b.apply(Command::AddProc(lp(150.0, Chain::Serial, Input::A)));
        let mut e = engine(b);
        e.note_on(48, 1.0);
        assert!(highs(&run(&mut e, 24000).0) > h_dry * 0.9, "group B untouched by a group A filter");
    }

    #[test]
    fn a_frozen_node_costs_nothing_and_changes_the_sound_as_if_removed() {
        let mut g = plain();
        g.apply(Command::AddProc(lp(150.0, Chain::Serial, Input::Sum)));
        let mut e = engine(g.clone());
        e.note_on(48, 1.0);
        let dark = highs(&run(&mut e, 24000).0);
        g.apply(Command::ToggleFreeze(Column::Proc, 0));
        let mut e = engine(g.clone());
        e.note_on(48, 1.0);
        let open = highs(&run(&mut e, 24000).0);
        assert!(open > dark * 4.0, "the frozen filter passes the sound dry");
        g.apply(Command::ToggleFreeze(Column::Source, 0));
        let mut e = engine(g);
        e.note_on(48, 1.0);
        let (l, r) = run(&mut e, 4800);
        assert!(l.iter().chain(&r).all(|v| *v == 0.0), "a frozen source is silent");
    }

    #[test]
    fn an_envelope_routed_to_the_cutoff_opens_and_closes_the_sound() {
        let mut g = plain();
        g.apply(Command::AddProc(lp(250.0, Chain::Serial, Input::Sum)));
        let mut env = Modulator::env();
        env.adsr = Adsr { attack: 0.0, decay: 0.15, sustain: 0.0, release: 0.1 };
        g.apply(Command::AddMod(env));
        assert!(g.apply(Command::Connect(Route { on: true, src: 0, col: Column::Proc, node: 0, param: P_MAIN, amount: 0.8 })));
        let mut e = engine(g);
        e.note_on(48, 1.0);
        let (l, _) = run(&mut e, 48000);
        let early = highs(&l[..1200]);
        let late = highs(&l[36000..]);
        assert!(early > late * 2.5, "bright at first, dark later: {early} vs {late}");
    }

    #[test]
    fn an_lfo_routed_to_pitch_makes_vibrato_and_a_synced_one_follows_the_tempo() {
        let mut g = plain();
        g.sources[0].wave = Wave::Sine;
        let mut lfo = Modulator::lfo();
        lfo.rate = 6.0;
        g.apply(Command::AddMod(lfo));
        g.apply(Command::Connect(Route { on: true, src: 0, col: Column::Source, node: 0, param: S_SEMI, amount: 0.25 }));
        let mut e = engine(g);
        e.note_on(57, 1.0);
        let (l, _) = run(&mut e, 48000);
        let w: Vec<f32> = (0..8).map(|i| hz(&l[i * 6000..(i + 1) * 6000])).collect();
        let (lo, hi) = (w.iter().cloned().fold(f32::MAX, f32::min), w.iter().cloned().fold(0.0, f32::max));
        assert!(hi > lo * 1.03, "the pitch moves: {w:?}");
        // Tremolo at one beat a cycle and 120 bpm is 2 Hz: four dips in two seconds.
        let mut t = plain();
        t.sources[0].wave = Wave::Sine;
        let mut lfo = Modulator::lfo();
        lfo.beats = 1.0;
        t.apply(Command::AddMod(lfo));
        t.apply(Command::Connect(Route { on: true, src: 0, col: Column::Source, node: 0, param: S_LEVEL, amount: -0.5 }));
        t.sources[0].level = 0.5;
        let mut e = engine(t);
        e.set_tempo(120.0);
        e.note_on(57, 1.0);
        let (l, _) = run(&mut e, 96000);
        // Loudness in 50 ms steps; count the rising passes through the middle.
        let env: Vec<f32> = l.chunks(2400).map(rms).collect();
        let mid = (env.iter().cloned().fold(0.0, f32::max) + env.iter().cloned().fold(f32::MAX, f32::min)) / 2.0;
        let crossings = env.windows(2).filter(|w| w[0] < mid && w[1] >= mid).count();
        assert!((3..=5).contains(&crossings), "about two cycles a second over two seconds: {crossings}");
    }

    #[test]
    fn one_oscillator_can_bend_the_phase_of_another() {
        let build = |fm: f32| {
            let mut g = plain();
            g.sources[0].wave = Wave::Sine;
            let mut m = Source::osc();
            m.wave = Wave::Sine;
            m.semi = 12.0;
            m.level = 0.0;
            g.apply(Command::AddSource(m));
            g.sources[0].fm_from = 1;
            g.sources[0].fm_amt = fm;
            g
        };
        let rate = |fm| {
            let mut e = engine(build(fm));
            e.note_on(45, 1.0);
            let (l, _) = run(&mut e, 24000);
            // The more FM, the more partials, the more zero crossings per cycle of the output.
            l[4800..].windows(2).filter(|w| w[0].signum() != w[1].signum()).count()
        };
        // At zero the plain sine; with FM the wave changes.
        assert!(rate(4.0) != rate(0.0), "the sound changes with FM");
    }

    #[test]
    fn commands_keep_routes_and_fm_links_in_step_with_the_nodes() {
        let mut g = Graph::empty(String::new());
        for _ in 0..3 {
            g.apply(Command::AddSource(Source::osc()));
            g.apply(Command::AddMod(Modulator::lfo()));
        }
        g.sources[0].fm_from = 2;
        let r = |src, node| Route { on: true, src, col: Column::Source, node, param: S_LEVEL, amount: 0.5 };
        assert!(g.apply(Command::Connect(r(0, 0))));
        assert!(g.apply(Command::Connect(r(1, 1))));
        assert!(g.apply(Command::Connect(r(2, 2))));
        // The same destination again changes its amount.
        assert!(g.apply(Command::Connect(Route { amount: 0.25, ..r(2, 2) })));
        assert_eq!(g.n_route, 3);
        // Removing modulator 1 takes its route and renumbers the later one.
        assert!(g.apply(Command::Remove(Column::Mod, 1)));
        assert_eq!(g.n_mod, 2);
        assert_eq!(g.routes().iter().map(|r| (r.src, r.node)).collect::<Vec<_>>(), vec![(0, 0), (1, 2)]);
        // Removing source 1: the FM link from 2 becomes 1, and the route to node 2 goes to node 1.
        assert!(g.apply(Command::Remove(Column::Source, 1)));
        assert_eq!(g.sources[0].fm_from, 1);
        assert_eq!(g.routes().iter().map(|r| (r.src, r.node)).collect::<Vec<_>>(), vec![(0, 0), (1, 1)]);
        // Moving source 0 to the end renumbers the links to follow it.
        g.sources[0].level = 0.11;
        assert!(g.apply(Command::Move(Column::Source, 0, 1)));
        assert_eq!(g.sources[1].level, 0.11);
        assert_eq!(g.routes().iter().map(|r| (r.src, r.node)).collect::<Vec<_>>(), vec![(0, 1), (1, 0)]);
        assert_eq!(g.sources[1].fm_from, 0, "the link still points at the oscillator it did");
        assert!(!g.apply(Command::Remove(Column::Proc, 0)), "nothing to remove");
        assert!(!g.apply(Command::Connect(Route { src: 9, ..r(0, 0) })), "no such modulator");
        // A full column takes no more.
        let mut full = Graph::empty(String::new());
        for _ in 0..MAX_NODES {
            assert!(full.apply(Command::AddProc(Proc::filter(Filter::Lp12))));
        }
        assert!(!full.apply(Command::AddProc(Proc::filter(Filter::Lp12))));
    }

    #[test]
    fn the_text_round_trips_and_wrong_lines_are_skipped() {
        let mut g = Graph::default();
        g.name = "Test".into();
        g.category = 3;
        g.sources[0].wave = Wave::Additive;
        g.sources[0].harmonics = [0.5; HARMONICS];
        g.sources[0].fm_from = -1;
        g.apply(Command::AddSource(Source::noise(Noise::Pink)));
        g.apply(Command::AddProc(Proc::effect(ProcKind::Crush)));
        let mut m = Modulator::lfo();
        m.beats = 0.5;
        g.apply(Command::AddMod(m));
        g.apply(Command::AddMod(Modulator::of(ModKind::Macro)));
        g.apply(Command::Connect(Route { on: true, src: 0, col: Column::Proc, node: 0, param: P_MAIN, amount: -0.25 }));
        g.master.macros[3] = 0.4;
        g.master.oversample = 4;
        g.master.dither = true;
        let (back, skipped) = Graph::from_text(&g.to_text());
        assert_eq!(skipped, 0);
        assert_eq!(back, g);
        let (p, skipped) = Graph::from_text("format = 2\nsource = nonsense\nname = Ok\nproc = 1 filter serial sum 1 800 0.2 0 0 lp12\nbogus\n");
        assert_eq!((p.name.as_str(), p.n_proc, p.n_src, skipped), ("Ok", 1, 0, 2));
    }

    #[test]
    fn every_factory_graph_sounds_round_trips_and_every_category_has_one() {
        let all = factory();
        for c in 0..7 {
            assert!(all.iter().any(|g| g.category == c), "category {c}");
        }
        for g in all {
            let (back, skipped) = Graph::from_text(&g.to_text());
            assert_eq!((skipped, &back), (0, &g), "{}", g.name);
            let name = g.name.clone();
            let mut e = engine(g);
            e.note_on(48, 0.9);
            e.note_on(55, 0.9);
            let (l, r) = run(&mut e, 36000);
            assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 2.0), "{name}");
            assert!(rms(&l[2400..14400]) > 0.003, "{name} sounds: {}", rms(&l[2400..14400]));
        }
    }

    #[test]
    fn the_old_fixed_patches_still_open_and_play_at_the_same_pitch() {
        for old in crate::synth::factory() {
            let (g, skipped) = Graph::from_text(&old.to_text());
            assert_eq!(skipped, 0, "{}", old.name);
            assert_eq!(g.name, old.name);
            let mut e = engine(g);
            e.note_on(45, 0.9);
            let (l, r) = run(&mut e, 24000);
            assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 3.0), "{}", old.name);
            assert!(rms(&l[2400..12000]) > 0.002, "{} sounds: {}", old.name, rms(&l[2400..12000]));
        }
        // The plain saw: the same pitch as the old engine.
        let old = crate::synth::Patch::default();
        let mut s = crate::synth::Synth::new(RATE);
        s.patch = old.clone();
        s.patch.amp = Adsr { attack: 0.0, decay: 1.0, sustain: 1.0, release: 0.05 };
        s.note_on(57, 1.0);
        let (mut ol, mut or) = (vec![0.0; 24000], vec![0.0; 24000]);
        s.render(&mut ol, &mut or);
        let mut g = Graph::from_patch(&old);
        g.master.amp = s.patch.amp;
        let mut e = engine(g);
        e.note_on(57, 1.0);
        let (nl, _) = run(&mut e, 24000);
        assert!((hz(&nl[4800..]) - hz(&ol[4800..])).abs() < 4.0, "{} vs {}", hz(&nl[4800..]), hz(&ol[4800..]));
    }

    #[test]
    fn every_node_kind_makes_finite_sound_at_the_extremes() {
        let mut g = plain();
        g.master.macros = [1.0; MACROS];
        g.sources[0].unison = 7;
        g.sources[0].wave = Wave::Additive;
        g.sources[0].harmonics = [1.0; HARMONICS];
        g.apply(Command::AddSource(Source::noise(Noise::Crushed)));
        g.apply(Command::AddSource(Source::noise(Noise::Pink)));
        let mut o = Source::osc();
        o.wave = Wave::Pulse;
        o.fm_from = 0;
        o.fm_amt = 4.0;
        g.apply(Command::AddSource(o));
        for f in Filter::ALL {
            g.apply(Command::AddProc(Proc { reso: 1.0, main: 20000.0, ..Proc::filter(*f) }));
        }
        for k in [ProcKind::Drive, ProcKind::Crush, ProcKind::Width] {
            g.apply(Command::AddProc(Proc { chain: Chain::Parallel, ..Proc::effect(k) }));
        }
        for k in [ModKind::Lfo, ModKind::Env, ModKind::Macro, ModKind::Velocity, ModKind::Key] {
            g.apply(Command::AddMod(Modulator::of(k)));
        }
        for m in 0..5u8 {
            for n in 0..g.n_src as u8 {
                for p in 0..7u8 {
                    g.apply(Command::Connect(Route { on: true, src: m, col: Column::Source, node: n, param: p, amount: 1.0 }));
                }
            }
            for n in 0..g.n_proc as u8 {
                for p in 0..3u8 {
                    g.apply(Command::Connect(Route { on: true, src: m, col: Column::Proc, node: n, param: p, amount: -1.0 }));
                }
            }
        }
        for over in [1, 2, 4] {
            g.master.oversample = over;
            g.master.dither = true;
            g.master.softclip = 1.0;
            let mut e = engine(g.clone());
            e.note_on(24, 1.0);
            e.note_on(100, 1.0);
            let (l, r) = run(&mut e, 12000);
            assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 1.5), "oversample {over}");
        }
    }

    #[test]
    fn oversampling_the_clipper_lowers_aliasing() {
        let alias = |over: u8| {
            let mut g = plain();
            g.sources[0].wave = Wave::Sine;
            g.sources[0].level = 1.0;
            g.master.gain = 3.0;
            g.master.softclip = 1.0;
            g.master.oversample = over;
            let mut e = engine(g);
            e.note_on(115, 1.0); // about 6.3 kHz
            let hz = midi_hz(115.0);
            let (l, _) = run(&mut e, 48000);
            // The 5th harmonic (33 kHz) folds back to 48000 - 5f.
            let f = 48000.0 - 5.0 * hz;
            let (mut re, mut im) = (0.0f32, 0.0f32);
            for (i, v) in l[4800..].iter().enumerate() {
                let a = TAU * f * i as f32 / RATE;
                re += v * a.cos();
                im += v * a.sin();
            }
            (re * re + im * im).sqrt() / (l.len() - 4800) as f32
        };
        let (plain, over) = (alias(1), alias(4));
        assert!(over < plain * 0.7, "less aliasing at 4x: {over} vs {plain}");
        // And a quiet low note passes unchanged by the oversampling filters.
        let level = |over: u8| {
            let mut g = plain_sine();
            g.master.oversample = over;
            let mut e = engine(g);
            e.note_on(57, 1.0);
            rms(&run(&mut e, 24000).0[4800..])
        };
        let (a, b) = (level(1), level(4));
        assert!((a / b - 1.0).abs() < 0.05, "unity gain: {a} vs {b}");
    }

    fn plain_sine() -> Graph {
        let mut g = plain();
        g.sources[0].wave = Wave::Sine;
        g.sources[0].level = 0.3;
        g.master.softclip = 0.0;
        g
    }

    #[test]
    fn glide_voices_and_the_tail_behave() {
        let mut g = plain_sine();
        g.master.glide = 0.2;
        let mut e = engine(g.clone());
        e.note_on(45, 1.0);
        run(&mut e, 12000);
        e.note_on(57, 1.0);
        let (l, _) = run(&mut e, 2400);
        assert!(hz(&l[..1200]) > 0.0);
        // More notes than voices: the oldest are stolen.
        let mut e = engine(g);
        for k in 0..20 {
            e.note_on(40 + k, 1.0);
        }
        assert_eq!(e.active_voices(), VOICES);
        for k in 0..20 {
            e.note_off(40 + k);
        }
        run(&mut e, 48000);
        assert_eq!(e.active_voices(), 0, "every tail dies");
    }

    #[test]
    fn a_new_graph_can_be_swapped_in_while_notes_sound() {
        let mut e = engine(plain_sine());
        e.note_on(57, 1.0);
        run(&mut e, 4800);
        let mut spare = Box::new(plain_sine());
        spare.sources[0].level = 0.0;
        e.swap_graph(&mut spare);
        assert_eq!(spare.sources[0].level, 0.3, "the old graph came back to the caller");
        let (l, _) = run(&mut e, 4800);
        assert!(rms(&l[2400..]) < 1e-6, "the new graph is the one that sounds");
    }
}
