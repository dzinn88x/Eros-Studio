// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Synth's editor: three columns (sources, processing, modulation) of cards that scroll, a header with the output
//! section, the eight macros, an oscilloscope and the load meters, and a keyboard. Edits to the graph go through
//! [`Shared::edit`] (the `EngineCommand`s); the output section and macros are host parameters.
//!
//! Drag a knob up or down (Shift: fine), turn the wheel over it, double-click to reset it; click a chip to go to its next
//! choice (right click: back). Drag a modulator's pin onto a knob to modulate it: the route shows in the modulator's
//! card as a bar (drag it sideways for the amount, `x` removes it) and as a ring on the knob. The wheel over empty
//! space scrolls a column. Windows hosts show their own parameter view (there is no window code for it).

use std::sync::Arc;

use nice_plug::context::gui::GuiContext;
use os_dsp::lego_tools::{vibe, VIBE_WORDS};
use os_dsp::lego::{
    param_names, Chain, Column, Command, Filter, Graph, Input, LfoShape, ModKind, Modulator, Noise, Pin, Proc, ProcKind, Route, Source, SourceKind, Wave, MACROS,
    MAX_NODES, UNISON_MAX,
};
use os_panel::app::{App, AppEditor, Event};
use os_panel::{Hit, Logic};
use os_theme::Color;
use os_ui::{Canvas, Font, Rect};

use crate::{Shared, SynthParams, KEY_COUNT, KEY_LOW, SCOPE};

pub const W: u32 = 1120;
pub const H: u32 = 700;

const BG: Color = Color::rgb(0x16181c);
const PANEL: Color = Color::rgb(0x20242a);
const CARD: Color = Color::rgb(0x282d35);
const CARD_OFF: Color = Color::rgb(0x21242a);
const EDGE: Color = Color::rgb(0x3a4049);
const TEXT: Color = Color::rgb(0xd9dde3);
const DIM: Color = Color::rgb(0x8b929d);
const FAINT: Color = Color::rgb(0x5d636d);
const TRACK: Color = Color::rgb(0x12141a);
const SRC: Color = Color::rgb(0xf0a030);
const PROC: Color = Color::rgb(0x3fc4b0);
const MOD: Color = Color::rgb(0xb07af0);
const WHITE_KEY: Color = Color::rgb(0xe6e8ec);
const BLACK_KEY: Color = Color::rgb(0x23262b);

const COL_X: [f32; 3] = [10.0, 376.0, 742.0];
const COL_W: f32 = 356.0;
const BODY_TOP: f32 = 132.0;
const BODY_BOTTOM: f32 = 630.0;
const KEY_Y: f32 = 640.0;
const KEY_H: f32 = 52.0;
const KNOB: f32 = 46.0;

fn col_of(c: Column) -> usize {
    match c {
        Column::Source => 0,
        Column::Proc => 1,
        Column::Mod => 2,
    }
}

fn accent(c: Column) -> Color {
    [SRC, PROC, MOD][col_of(c)]
}

// ---------------------------------------------------------------------------------------------------------------
// What a node's controls edit

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Level,
    Semi,
    Cents,
    Pw,
    Detune,
    Spread,
    FmAmt,
    Wave,
    Unison,
    Out,
    FmFrom,
    NoiseKind,
    Main,
    Reso,
    Mix,
    Key,
    Kind,
    FilterKind,
    Chain,
    Input,
    Vowel,
    Rate,
    Shape,
    Beats,
    Att,
    Dec,
    Sus,
    Rel,
    Index,
}

#[derive(Clone, Copy)]
enum Scale {
    Lin,
    Log,
    Sqrt,
}

const BEATS: [f32; 7] = [0.0, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0];

fn osc_of(g: &Graph, i: usize) -> bool {
    g.sources[i].kind == SourceKind::Osc
}

/// The range a knob covers: (min, max, scale).
fn range(g: &Graph, col: Column, i: usize, f: Field) -> (f32, f32, Scale) {
    match f {
        Field::Level | Field::Spread | Field::Reso | Field::Mix | Field::Sus => (0.0, 1.0, Scale::Lin),
        Field::Semi => (-24.0, 24.0, Scale::Lin),
        Field::Cents => (-100.0, 100.0, Scale::Lin),
        Field::Pw => (0.05, 0.95, Scale::Lin),
        Field::Detune => (0.0, 50.0, Scale::Lin),
        Field::FmAmt => (0.0, 4.0, Scale::Lin),
        Field::Key => (-1.0, 1.0, Scale::Lin),
        Field::Rate => (0.05, 30.0, Scale::Log),
        Field::Att | Field::Dec | Field::Rel => (0.0, 8.0, Scale::Sqrt),
        Field::Main if col == Column::Proc => match g.procs[i].kind {
            ProcKind::Filter => (20.0, 20000.0, Scale::Log),
            ProcKind::Drive => (0.0, 1.0, Scale::Lin),
            ProcKind::Crush => (2.0, 16.0, Scale::Lin),
            ProcKind::Width => (0.0, 2.0, Scale::Lin),
        },
        _ => (0.0, 1.0, Scale::Lin),
    }
}

fn to_norm(v: f32, (lo, hi, s): (f32, f32, Scale)) -> f32 {
    let n = match s {
        Scale::Lin => (v - lo) / (hi - lo),
        Scale::Log => (v / lo).max(1e-9).ln() / (hi / lo).ln(),
        Scale::Sqrt => ((v - lo) / (hi - lo)).max(0.0).sqrt(),
    };
    n.clamp(0.0, 1.0)
}

fn from_norm(n: f32, (lo, hi, s): (f32, f32, Scale)) -> f32 {
    let n = n.clamp(0.0, 1.0);
    match s {
        Scale::Lin => lo + n * (hi - lo),
        Scale::Log => lo * (hi / lo).powf(n),
        Scale::Sqrt => lo + n * n * (hi - lo),
    }
}

/// A knob's plain value.
fn plain(g: &Graph, col: Column, i: usize, f: Field) -> f32 {
    match col {
        Column::Source => {
            let s = &g.sources[i];
            match f {
                Field::Level => s.level,
                Field::Semi => s.semi,
                Field::Cents => s.cents,
                Field::Pw => s.pw,
                Field::Detune => s.detune,
                Field::Spread => s.spread,
                Field::FmAmt => s.fm_amt,
                _ => 0.0,
            }
        }
        Column::Proc => {
            let p = &g.procs[i];
            match f {
                Field::Main => p.main,
                Field::Reso => p.reso,
                Field::Mix => p.mix,
                Field::Key => p.key_track,
                _ => 0.0,
            }
        }
        Column::Mod => {
            let m = &g.mods[i];
            match f {
                Field::Rate => m.rate,
                Field::Att => m.adsr.attack,
                Field::Dec => m.adsr.decay,
                Field::Sus => m.adsr.sustain,
                Field::Rel => m.adsr.release,
                _ => 0.0,
            }
        }
    }
}

/// The command that sets a knob to `v`.
fn put(g: &Graph, col: Column, i: usize, f: Field, v: f32) -> Command {
    match col {
        Column::Source => {
            let mut s = g.sources[i];
            match f {
                Field::Level => s.level = v,
                Field::Semi => s.semi = v.round(),
                Field::Cents => s.cents = v,
                Field::Pw => s.pw = v,
                Field::Detune => s.detune = v,
                Field::Spread => s.spread = v,
                Field::FmAmt => s.fm_amt = v,
                _ => {}
            }
            Command::SetSource(i, s)
        }
        Column::Proc => {
            let mut p = g.procs[i];
            match f {
                Field::Main => p.main = v,
                Field::Reso => p.reso = v,
                Field::Mix => p.mix = v,
                Field::Key => p.key_track = v,
                _ => {}
            }
            Command::SetProc(i, p)
        }
        Column::Mod => {
            let mut m = g.mods[i];
            match f {
                Field::Rate => m.rate = v,
                Field::Att => m.adsr.attack = v,
                Field::Dec => m.adsr.decay = v,
                Field::Sus => m.adsr.sustain = v,
                Field::Rel => m.adsr.release = v,
                _ => {}
            }
            Command::SetMod(i, m)
        }
    }
}

/// The node as a new one of its kind starts, for the double-click reset.
fn fresh(g: &Graph, col: Column, i: usize) -> Graph {
    let mut n = Graph::empty(String::new());
    match col {
        Column::Source => {
            n.apply(Command::AddSource(if g.sources[i].kind == SourceKind::Osc { Source::osc() } else { Source::noise(g.sources[i].noise) }));
        }
        Column::Proc => {
            n.apply(Command::AddProc(if g.procs[i].kind == ProcKind::Filter { Proc::filter(g.procs[i].filter) } else { Proc::effect(g.procs[i].kind) }));
        }
        Column::Mod => {
            n.apply(Command::AddMod(Modulator::of(g.mods[i].kind)));
        }
    }
    n
}

fn next<T: Copy + PartialEq>(all: &[T], cur: T, back: bool) -> T {
    let i = all.iter().position(|v| *v == cur).unwrap_or(0) as i64;
    all[(i + if back { -1 } else { 1 }).rem_euclid(all.len() as i64) as usize]
}

/// The command a click on a chip makes (`back`: the other way round).
fn cycle(g: &Graph, col: Column, i: usize, f: Field, back: bool) -> Option<Command> {
    Some(match col {
        Column::Source => {
            let mut s = g.sources[i];
            match f {
                Field::Wave => s.wave = next(&[Wave::Sine, Wave::Triangle, Wave::Saw, Wave::Pulse, Wave::Additive], s.wave, back),
                Field::Unison => s.unison = ((s.unison as i64 - 1 + if back { -1 } else { 1 }).rem_euclid(UNISON_MAX as i64) + 1) as u8,
                Field::Out => s.out = next(Pin::ALL, s.out, back),
                Field::NoiseKind => s.noise = next(&[Noise::White, Noise::Pink, Noise::Crushed], s.noise, back),
                Field::FmFrom => {
                    // -1 (none), then every other source.
                    let mut opts: Vec<i8> = vec![-1];
                    opts.extend((0..g.n_src as i8).filter(|k| *k as usize != i));
                    s.fm_from = next(&opts, s.fm_from, back);
                }
                _ => return None,
            }
            Command::SetSource(i, s)
        }
        Column::Proc => {
            let mut p = g.procs[i];
            match f {
                Field::Kind => {
                    // A new kind starts from that kind's own values, keeping the routing.
                    let k = next(ProcKind::ALL, p.kind, back);
                    let n = if k == ProcKind::Filter { Proc::filter(p.filter) } else { Proc::effect(k) };
                    p = Proc { chain: p.chain, input: p.input, on: p.on, ..n };
                }
                Field::FilterKind => p.filter = next(Filter::ALL, p.filter, back),
                Field::Chain => p.chain = next(Chain::ALL, p.chain, back),
                Field::Input => p.input = next(Input::ALL, p.input, back),
                Field::Vowel => p.vowel = (p.vowel + if back { 4 } else { 1 }) % 5,
                _ => return None,
            }
            Command::SetProc(i, p)
        }
        Column::Mod => {
            let mut m = g.mods[i];
            match f {
                Field::Shape => m.shape = next(LfoShape::ALL, m.shape, back),
                Field::Beats => m.beats = next(&BEATS, m.beats, back),
                Field::Index => m.index = ((m.index as i64 + if back { -1 } else { 1 }).rem_euclid(MACROS as i64)) as u8,
                _ => return None,
            }
            Command::SetMod(i, m)
        }
    })
}

fn chip_text(g: &Graph, col: Column, i: usize, f: Field) -> String {
    match col {
        Column::Source => {
            let s = &g.sources[i];
            match f {
                Field::Wave => s.wave.name().to_string(),
                Field::Unison => format!("unison {}", s.unison),
                Field::Out => format!("out {}", s.out.name()),
                Field::NoiseKind => s.noise.name().to_string(),
                Field::FmFrom => if s.fm_from < 0 { "fm off".into() } else { format!("fm src {}", s.fm_from + 1) },
                _ => String::new(),
            }
        }
        Column::Proc => {
            let p = &g.procs[i];
            match f {
                Field::Kind => p.kind.name().to_string(),
                Field::FilterKind => p.filter.name().to_string(),
                Field::Chain => p.chain.name().to_string(),
                Field::Input => format!("in {}", p.input.name()),
                Field::Vowel => format!("vowel {}", ["a", "e", "i", "o", "u"][p.vowel.min(4) as usize]),
                _ => String::new(),
            }
        }
        Column::Mod => {
            let m = &g.mods[i];
            match f {
                Field::Shape => m.shape.name().to_string(),
                Field::Beats => if m.beats <= 0.0 { "free Hz".into() } else { format!("{} beat", m.beats) },
                Field::Index => format!("macro {}", m.index + 1),
                _ => String::new(),
            }
        }
    }
}

fn knob_text(g: &Graph, col: Column, i: usize, f: Field) -> String {
    let v = plain(g, col, i, f);
    match f {
        Field::Level | Field::Spread | Field::Reso | Field::Mix | Field::Sus | Field::Pw | Field::Key => format!("{:.0}%", v * 100.0),
        Field::Semi => format!("{:+.0}", v),
        Field::Cents => format!("{:+.0}c", v),
        Field::Detune => format!("{:.0}c", v),
        Field::FmAmt => format!("{v:.1}"),
        Field::Rate => format!("{v:.1}Hz"),
        Field::Att | Field::Dec | Field::Rel => format!("{v:.2}s"),
        Field::Main => match g.procs[i].kind {
            ProcKind::Filter => if v >= 1000.0 { format!("{:.1}k", v / 1000.0) } else { format!("{v:.0}") },
            ProcKind::Crush => format!("{v:.0} bit"),
            ProcKind::Drive | ProcKind::Width => format!("{:.0}%", v * 100.0),
        },
        _ => String::new(),
    }
}

/// The destination id of a knob a modulator can reach.
fn mod_param(col: Column, f: Field) -> Option<u8> {
    use os_dsp::lego::*;
    match (col, f) {
        (Column::Source, Field::Level) => Some(S_LEVEL),
        (Column::Source, Field::Semi) => Some(S_SEMI),
        (Column::Source, Field::Cents) => Some(S_CENTS),
        (Column::Source, Field::Pw) => Some(S_PW),
        (Column::Source, Field::Detune) => Some(S_DETUNE),
        (Column::Source, Field::Spread) => Some(S_SPREAD),
        (Column::Source, Field::FmAmt) => Some(S_FM),
        (Column::Proc, Field::Main) => Some(P_MAIN),
        (Column::Proc, Field::Reso) => Some(P_RESO),
        (Column::Proc, Field::Mix) => Some(P_MIX),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// A random sound

fn rng(state: &mut u64) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 40) as f32 / (1u64 << 24) as f32
}

/// A new graph from a seed: one to three oscillators, maybe noise, a filter, maybe an effect, an envelope and an LFO
/// routed to something.
pub fn randomize(seed: u64) -> Graph {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut r = move || rng(&mut s);
    let mut g = Graph::empty("Random".into());
    g.category = (r() * 7.0) as usize % 7;
    for k in 0..1 + (r() * 3.0) as usize {
        let mut o = Source::osc();
        o.wave = [Wave::Sine, Wave::Triangle, Wave::Saw, Wave::Pulse][(r() * 4.0) as usize % 4];
        o.semi = [-12.0, 0.0, 0.0, 7.0, 12.0][(r() * 5.0) as usize % 5];
        o.cents = (r() - 0.5) * 20.0;
        o.unison = 1 + (r() * 5.0) as u8;
        o.detune = 5.0 + r() * 20.0;
        o.level = 0.4 + r() * 0.4;
        o.pw = 0.2 + r() * 0.6;
        if k > 0 && r() < 0.3 {
            o.fm_from = 0;
            o.fm_amt = r() * 1.5;
        }
        g.apply(Command::AddSource(o));
    }
    if r() < 0.3 {
        let mut n = Source::noise([Noise::White, Noise::Pink][(r() * 2.0) as usize % 2]);
        n.level = 0.05 + r() * 0.2;
        g.apply(Command::AddSource(n));
    }
    let mut f = Proc::filter([Filter::Lp12, Filter::Lp24, Filter::Hp12, Filter::Band, Filter::Notch][(r() * 5.0) as usize % 5]);
    f.main = 300.0 * (8000.0f32 / 300.0).powf(r());
    f.reso = 0.1 + r() * 0.5;
    g.apply(Command::AddProc(f));
    if r() < 0.5 {
        let kind = [ProcKind::Drive, ProcKind::Width, ProcKind::Crush][(r() * 3.0) as usize % 3];
        let mut e = Proc::effect(kind);
        e.chain = if r() < 0.5 { Chain::Parallel } else { Chain::Serial };
        if kind == ProcKind::Crush {
            e.main = 6.0 + r() * 8.0;
        }
        g.apply(Command::AddProc(e));
    }
    let mut env = Modulator::env();
    env.adsr.attack = r() * 0.3;
    env.adsr.decay = 0.1 + r() * 1.5;
    env.adsr.sustain = r() * 0.6;
    g.apply(Command::AddMod(env));
    let mut lfo = Modulator::lfo();
    lfo.rate = 0.2 + r() * 8.0;
    lfo.shape = next(LfoShape::ALL, LfoShape::Sine, r() < 0.5);
    g.apply(Command::AddMod(lfo));
    g.apply(Command::Connect(Route { on: true, src: 0, col: Column::Proc, node: 0, param: os_dsp::lego::P_MAIN, amount: 0.2 + r() * 0.5 }));
    let (col, node, param) = if r() < 0.5 { (Column::Source, 0, os_dsp::lego::S_CENTS) } else { (Column::Proc, 0, os_dsp::lego::P_RESO) };
    g.apply(Command::Connect(Route { on: true, src: 1, col, node, param, amount: 0.1 + r() * 0.3 }));
    g.clamp();
    g
}

// ---------------------------------------------------------------------------------------------------------------
// The editor

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    /// A host parameter (the `Logic` of `os-panel` handles it).
    Param(&'static str),
    Knob(Column, usize, Field),
    Chip(Column, usize, Field),
    Freeze(Column, usize),
    Remove(Column, usize),
    Move(Column, usize, bool),
    Add(Column, u8),
    Pin(usize),
    /// A route's bar: the route, the bar's left edge and width.
    Amount(usize, f32, f32),
    RouteDel(usize),
    Key(u8),
    Random,
    Init,
    Vibe,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Drag {
    None,
    Knob { col: Column, i: usize, f: Field, y0: f32, n0: f32 },
    Amount { route: usize, x0: f32, w: f32 },
    Pin { src: usize },
}

pub struct SynthUi {
    _params: Arc<SynthParams>,
    shared: Arc<Shared>,
    logic: Logic,
    pub g: Graph,
    hits: Vec<(Rect, Act)>,
    scroll: [f32; 3],
    content: [f32; 3],
    drag: Drag,
    hover: Option<Act>,
    held: Option<u8>,
    mouse: (f32, f32),
    /// The next word the Vibe button tries.
    vibe: usize,
}

const MASTER: &[(&str, &str)] = &[
    ("gain", "Gain"),
    ("glide", "Glide"),
    ("aa", "Atk"),
    ("ad", "Dec"),
    ("as", "Sus"),
    ("ar", "Rel"),
    ("softclip", "Clip"),
    ("over", "Over"),
    ("dither", "Dith"),
];
const MACRO_IDS: [(&str, &str); MACROS] = [("m1", "M1"), ("m2", "M2"), ("m3", "M3"), ("m4", "M4"), ("m5", "M5"), ("m6", "M6"), ("m7", "M7"), ("m8", "M8")];

const ADD: [&[(&str, u8)]; 3] = [
    &[("+ Osc", 0), ("+ Noise", 1)],
    &[("+ Filter", 0), ("+ Drive", 1), ("+ Crush", 2), ("+ Width", 3)],
    &[("+ LFO", 0), ("+ Env", 1), ("+ Macro", 2), ("+ Vel", 3), ("+ Key", 4)],
];

impl SynthUi {
    pub fn new(params: Arc<SynthParams>, shared: Arc<Shared>, ctx: Option<GuiContext>) -> SynthUi {
        let g = shared.snapshot();
        // The parameter pointers the logic holds point into `params`, which the editor keeps alive.
        let logic = Logic::new(&*params, ctx);
        SynthUi { _params: params, shared, logic, g, hits: Vec::new(), scroll: [0.0; 3], content: [0.0; 3], drag: Drag::None, hover: None, held: None, mouse: (0.0, 0.0), vibe: 0 }
    }

    fn at(&self, x: f32, y: f32) -> Option<Act> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    fn edit(&mut self, c: Command) -> bool {
        let ok = self.shared.edit(c);
        self.g = self.shared.snapshot();
        ok
    }

    // ----- painting

    fn knob(&mut self, c: &mut Canvas, clip: Rect, x: f32, y: f32, label: &str, norm: f32, text: &str, color: Color, act: Act, ring: Option<(f32, bool)>) {
        let small = Font::new(10);
        let cell = Rect::new(x, y, KNOB, 46.0);
        if cell.intersect(&clip).is_empty() {
            return;
        }
        let lit = self.hover == Some(act) || matches!(self.drag, Drag::Knob { .. }) && false;
        c.text_center(small, Rect::new(x, y, KNOB, 11.0), if lit { TEXT } else { DIM }, label);
        let (cx, cy, r) = (cell.cx(), y + 27.0, 12.0);
        c.fill_circle(cx, cy, r, TRACK);
        let start = 0.75 * std::f32::consts::PI;
        let sweep = 1.5 * std::f32::consts::PI;
        let n = norm.clamp(0.0, 1.0);
        c.arc(cx, cy, r - 1.5, start, sweep, 2.5, EDGE);
        c.arc(cx, cy, r - 1.5, start, sweep * n, 2.5, color);
        let a = start + sweep * n;
        c.line(cx + a.cos() * 3.0, cy + a.sin() * 3.0, cx + a.cos() * (r - 3.0), cy + a.sin() * (r - 3.0), 1.5, TEXT);
        if let Some((amount, _)) = ring {
            let end = (n + amount).clamp(0.0, 1.0);
            let (from, to) = if amount >= 0.0 { (n, end) } else { (end, n) };
            c.arc(cx, cy, r + 2.5, start + sweep * from, sweep * (to - from).max(0.01), 2.0, MOD);
        }
        if matches!(self.drag, Drag::Pin { .. }) && mod_target(act) {
            c.stroke_circle(cx, cy, r + 5.0, 1.5, MOD);
        }
        c.text_center(small, Rect::new(x - 3.0, y + 38.0, KNOB + 6.0, 10.0), if lit { TEXT } else { FAINT }, text);
        if let Some(r) = visible(Rect::new(cx - r - 3.0, y, 2.0 * r + 6.0, 46.0), clip) {
            self.hits.push((r, act));
        }
    }

    fn chip(&mut self, c: &mut Canvas, clip: Rect, r: Rect, text: &str, color: Color, act: Act) {
        if r.intersect(&clip).is_empty() {
            return;
        }
        let lit = self.hover == Some(act);
        c.fill_rrect(r, 4.0, if lit { EDGE } else { TRACK });
        c.stroke_rrect(r, 4.0, 1.0, if lit { color } else { EDGE });
        c.text_center(Font::new(10), r, color, text);
        if let Some(v) = visible(r, clip) {
            self.hits.push((v, act));
        }
    }

    fn button(&mut self, c: &mut Canvas, clip: Rect, r: Rect, text: &str, color: Color, act: Act) {
        self.chip(c, clip, r, text, color, act);
    }

    /// How tall a node's card is (a modulator's grows with its routes).
    fn card_h(&self, col: Column, i: usize) -> f32 {
        let n = if col == Column::Mod { self.g.routes().iter().filter(|r| r.src as usize == i).count() } else { 0 };
        28.0 + 50.0 + 28.0 + n as f32 * 19.0 + if n > 0 { 4.0 } else { 0.0 }
    }

    /// One node card at `y`; returns its height.
    fn card(&mut self, c: &mut Canvas, clip: Rect, col: Column, i: usize, y: f32) -> f32 {
        let x = COL_X[col_of(col)];
        let color = accent(col);
        let (on, title) = match col {
            Column::Source => (self.g.sources[i].on, format!("{} {}", if osc_of(&self.g, i) { "Osc" } else { "Noise" }, i + 1)),
            Column::Proc => (self.g.procs[i].on, format!("{} {}", self.g.procs[i].kind.name(), i + 1)),
            Column::Mod => (self.g.mods[i].on, format!("{} {}", self.g.mods[i].kind.name(), i + 1)),
        };
        let h = self.card_h(col, i);
        let card = Rect::new(x, y, COL_W, h);
        if card.intersect(&clip).is_empty() {
            return h;
        }
        c.fill_rrect(card, 6.0, if on { CARD } else { CARD_OFF });
        c.stroke_rrect(card, 6.0, 1.0, if on { EDGE } else { Color::rgb(0x2c3037) });
        let small = Font::new(11);
        let fg = if on { TEXT } else { FAINT };
        let accent = if on { color } else { FAINT };
        // Title row: freeze switch, name, move / remove.
        self.chip(c, clip, Rect::new(x + 8.0, y + 6.0, 34.0, 16.0), if on { "on" } else { "frozen" }, accent, Act::Freeze(col, i));
        c.text(small, x + 50.0, y + 7.0, fg, &title);
        let bx = x + COL_W - 8.0;
        self.chip(c, clip, Rect::new(bx - 16.0, y + 6.0, 16.0, 16.0), "x", DIM, Act::Remove(col, i));
        self.chip(c, clip, Rect::new(bx - 36.0, y + 6.0, 16.0, 16.0), "v", DIM, Act::Move(col, i, true));
        self.chip(c, clip, Rect::new(bx - 56.0, y + 6.0, 16.0, 16.0), "^", DIM, Act::Move(col, i, false));
        if col == Column::Mod {
            // The pin: drag it onto a knob.
            let (px, py) = (bx - 80.0, y + 14.0);
            let live = matches!(self.drag, Drag::Pin { src } if src == i);
            c.fill_circle(px, py, 6.0, if live { MOD } else { TRACK });
            c.stroke_circle(px, py, 6.0, 1.5, MOD);
            c.text_right(Font::new(9), px - 9.0, y + 9.0, DIM, "drag to modulate");
            if let Some(v) = visible(Rect::new(px - 8.0, py - 8.0, 16.0, 16.0), clip) {
                self.hits.push((v, Act::Pin(i)));
            }
        }
        // Knobs and chips.
        let ky = y + 28.0;
        let cy = y + 28.0 + 50.0 - 2.0;
        let g = self.g.clone();
        let knobs: Vec<(Field, &str)> = match col {
            Column::Source if osc_of(&g, i) => vec![(Field::Level, "Level"), (Field::Semi, "Semi"), (Field::Cents, "Fine"), (Field::Pw, "Width"), (Field::Detune, "Detune"), (Field::Spread, "Spread"), (Field::FmAmt, "FM")],
            Column::Source => vec![(Field::Level, "Level")],
            Column::Proc => match g.procs[i].kind {
                ProcKind::Filter => vec![(Field::Main, "Cutoff"), (Field::Reso, "Reso"), (Field::Key, "Key"), (Field::Mix, "Mix")],
                ProcKind::Drive => vec![(Field::Main, "Drive"), (Field::Mix, "Mix")],
                ProcKind::Crush => vec![(Field::Main, "Bits"), (Field::Mix, "Mix")],
                ProcKind::Width => vec![(Field::Main, "Width"), (Field::Mix, "Mix")],
            },
            Column::Mod => match g.mods[i].kind {
                ModKind::Lfo if g.mods[i].beats <= 0.0 => vec![(Field::Rate, "Rate")],
                ModKind::Env => vec![(Field::Att, "A"), (Field::Dec, "D"), (Field::Sus, "S"), (Field::Rel, "R")],
                _ => vec![],
            },
        };
        for (k, (f, label)) in knobs.iter().enumerate() {
            let n = to_norm(plain(&g, col, i, *f), range(&g, col, i, *f));
            let ring = mod_param(col, *f).and_then(|p| g.routes().iter().find(|r| r.col == col && r.node as usize == i && r.param == p && r.on)).map(|r| (r.amount, true));
            self.knob(c, clip, x + 10.0 + k as f32 * (KNOB + 2.0), ky, label, n, &knob_text(&g, col, i, *f), accent, Act::Knob(col, i, *f), ring);
        }
        if col == Column::Mod && g.mods[i].kind == ModKind::Macro {
            // The macro's value is a host parameter: its knob is here too.
            let id = MACRO_IDS[g.mods[i].index as usize % MACROS];
            self.param_knob(c, clip, x + 10.0, ky, id.0, id.1, accent);
        }
        let chips: Vec<Field> = match col {
            Column::Source if osc_of(&g, i) => vec![Field::Wave, Field::Unison, Field::Out, Field::FmFrom],
            Column::Source => vec![Field::NoiseKind, Field::Out],
            Column::Proc => match g.procs[i].kind {
                ProcKind::Filter if g.procs[i].filter == Filter::Formant => vec![Field::Kind, Field::FilterKind, Field::Vowel, Field::Chain, Field::Input],
                ProcKind::Filter => vec![Field::Kind, Field::FilterKind, Field::Chain, Field::Input],
                _ => vec![Field::Kind, Field::Chain, Field::Input],
            },
            Column::Mod => match g.mods[i].kind {
                ModKind::Lfo => vec![Field::Shape, Field::Beats],
                ModKind::Macro => vec![Field::Index],
                _ => vec![],
            },
        };
        let cw = (COL_W - 20.0 - 4.0 * (chips.len().max(1) as f32 - 1.0)) / chips.len().max(1) as f32;
        let cw = cw.min(84.0);
        for (k, f) in chips.iter().enumerate() {
            let r = Rect::new(x + 10.0 + k as f32 * (cw + 4.0), cy, cw, 20.0);
            self.chip(c, clip, r, &chip_text(&g, col, i, *f), accent, Act::Chip(col, i, *f));
        }
        // The routes this modulator makes.
        if col == Column::Mod {
            let mut ry = cy + 26.0;
            let routes: Vec<(usize, Route)> = g.routes().iter().copied().enumerate().filter(|(_, r)| r.src as usize == i).collect();
            for (ri, r) in routes {
                let osc = r.col != Column::Source || r.node as usize >= g.n_src || g.sources[r.node as usize].kind == SourceKind::Osc;
                let pname = param_names(r.col, osc).get(r.param as usize).copied().unwrap_or("?");
                let node = format!("{} {} {}", ["src", "proc", "mod"][col_of(r.col)], r.node + 1, pname);
                if Rect::new(x, ry, COL_W, 18.0).intersect(&clip).is_empty() {
                    ry += 19.0;
                    continue;
                }
                c.text(Font::new(10), x + 12.0, ry + 3.0, if r.on { TEXT } else { FAINT }, &format!("> {node}"));
                let bar = Rect::new(x + 150.0, ry + 4.0, 150.0, 10.0);
                c.fill_rrect(bar, 3.0, TRACK);
                let mid = bar.x + bar.w / 2.0;
                let end = mid + r.amount.clamp(-1.0, 1.0) * bar.w / 2.0;
                c.fill_rect(Rect::new(mid.min(end), bar.y, (end - mid).abs().max(1.0), bar.h), MOD);
                c.text(Font::new(9), bar.right() + 4.0, ry + 4.0, DIM, &format!("{:+.0}", r.amount * 100.0));
                if let Some(v) = visible(bar, clip) {
                    self.hits.push((v, Act::Amount(ri, bar.x, bar.w)));
                }
                self.chip(c, clip, Rect::new(x + COL_W - 26.0, ry + 1.0, 16.0, 16.0), "x", DIM, Act::RouteDel(ri));
                ry += 19.0;
            }
        }
        h
    }

    fn param_knob(&mut self, c: &mut Canvas, clip: Rect, x: f32, y: f32, id: &'static str, label: &str, color: Color) {
        let Some(s) = self.logic.vals.shown(id) else { return };
        if s.stepped {
            let r = Rect::new(x + 2.0, y + 12.0, KNOB + 8.0, 20.0);
            let lit = self.hover == Some(Act::Param(id));
            c.text_center(Font::new(10), Rect::new(x, y, KNOB + 12.0, 11.0), DIM, label);
            c.fill_rrect(r, 4.0, if lit { EDGE } else { TRACK });
            c.stroke_rrect(r, 4.0, 1.0, if lit { color } else { EDGE });
            c.text_center(Font::new(10), r, color, &s.text);
            if let Some(v) = visible(r, clip) {
                self.hits.push((v, Act::Param(id)));
            }
            return;
        }
        self.knob(c, clip, x, y, label, s.norm, &s.text, color, Act::Param(id), None);
    }

    fn header(&mut self, c: &mut Canvas) {
        let clip = Rect::new(0.0, 0.0, W as f32, H as f32);
        c.fill_rect(Rect::new(0.0, 0.0, W as f32, 98.0), PANEL);
        c.text(Font::new(15).bold(), 14.0, 10.0, TEXT, "EROS SYNTH");
        c.text(Font::new(10), 14.0, 30.0, DIM, if self.g.name.is_empty() { "modular" } else { &self.g.name });
        self.button(c, clip, Rect::new(14.0, 50.0, 64.0, 22.0), "Random", SRC, Act::Random);
        self.button(c, clip, Rect::new(84.0, 50.0, 44.0, 22.0), "Init", DIM, Act::Init);
        self.button(c, clip, Rect::new(14.0, 74.0, 64.0, 20.0), "Vibe", MOD, Act::Vibe);
        c.text(Font::new(9), 84.0, 78.0, DIM, VIBE_WORDS[self.vibe % VIBE_WORDS.len()]);
        for (k, (id, label)) in MASTER.iter().enumerate() {
            self.param_knob(c, clip, 150.0 + k as f32 * 58.0, 2.0, id, label, SRC);
        }
        for (k, (id, label)) in MACRO_IDS.iter().enumerate() {
            self.param_knob(c, clip, 150.0 + k as f32 * 58.0, 50.0, id, label, MOD);
        }
        // Scope and meters.
        let scope = Rect::new(900.0, 8.0, 200.0, 62.0);
        c.fill_rrect(scope, 4.0, TRACK);
        c.stroke_rrect(scope, 4.0, 1.0, EDGE);
        let s = self.shared.scope();
        let pts: Vec<(f32, f32)> = s.iter().enumerate().map(|(i, v)| (scope.x + 2.0 + (scope.w - 4.0) * i as f32 / (SCOPE - 1) as f32, scope.cy() - v.clamp(-1.0, 1.0) * (scope.h / 2.0 - 3.0))).collect();
        c.line(scope.x + 2.0, scope.cy(), scope.right() - 2.0, scope.cy(), 1.0, EDGE);
        c.polyline(&pts, 1.5, SRC);
        c.text(Font::new(10), 900.0, 76.0, DIM, &format!("CPU {:.0}%   voices {}", self.shared.cpu() * 100.0, self.shared.voices()));
    }

    fn column(&mut self, c: &mut Canvas, col: Column) {
        let ci = col_of(col);
        let x = COL_X[ci];
        let color = accent(col);
        let full = Rect::new(0.0, 0.0, W as f32, H as f32);
        c.text(Font::new(12).bold(), x + 2.0, 104.0, color, ["SOURCES", "PROCESSING", "MODULATION"][ci]);
        let mut bx = x + COL_W;
        for (label, kind) in ADD[ci].iter().rev() {
            let w = 14.0 + label.len() as f32 * 5.6;
            bx -= w;
            self.button(c, full, Rect::new(bx, 102.0, w, 22.0), label, color, Act::Add(col, *kind));
            bx -= 4.0;
        }
        let view = Rect::new(x - 2.0, BODY_TOP, COL_W + 4.0, BODY_BOTTOM - BODY_TOP);
        let total: f32 = (0..self.g.count(col)).map(|i| self.card_h(col, i) + 8.0).sum();
        self.scroll[ci] = self.scroll[ci].clamp(0.0, (total - view.h).max(0.0));
        c.push_clip(view);
        let mut y = BODY_TOP - self.scroll[ci];
        let n = self.g.count(col);
        for i in 0..n {
            y += self.card(c, view, col, i, y) + 8.0;
        }
        if n == 0 {
            c.text(Font::new(11), x + 8.0, y + 6.0, FAINT, "empty - add a block with the buttons above");
        }
        c.pop_clip();
        self.content[ci] = y + self.scroll[ci] - BODY_TOP;
        let max = (self.content[ci] - view.h).max(0.0);
        self.scroll[ci] = self.scroll[ci].clamp(0.0, max);
        if max > 0.0 {
            let t = self.scroll[ci] / max;
            let bar_h = (view.h * view.h / self.content[ci]).max(20.0);
            c.fill_rrect(Rect::new(x + COL_W + 1.0, view.y + t * (view.h - bar_h), 3.0, bar_h), 1.5, EDGE);
        }
    }

    fn keyboard(&mut self, c: &mut Canvas) {
        let clip = Rect::new(0.0, 0.0, W as f32, H as f32);
        let is_black = |n: u8| matches!(n % 12, 1 | 3 | 6 | 8 | 10);
        let whites: Vec<u8> = (KEY_LOW..KEY_LOW + KEY_COUNT).filter(|n| !is_black(*n)).collect();
        let ww = ((W as f32 - 20.0) / whites.len() as f32).min(30.0);
        let left = (W as f32 - ww * whites.len() as f32) / 2.0;
        let held = self.held;
        for (k, n) in whites.iter().enumerate() {
            let r = Rect::new(left + k as f32 * ww, KEY_Y, ww - 1.0, KEY_H);
            c.fill_rrect(r, 2.0, if held == Some(*n) { SRC } else { WHITE_KEY });
            if n % 12 == 0 {
                c.text_center(Font::new(9), Rect::new(r.x, r.bottom() - 13.0, r.w, 12.0), Color::rgb(0x555a63), &format!("C{}", n / 12 - 1));
            }
            self.hits.push((r, Act::Key(*n)));
        }
        let mut blacks = Vec::new();
        for n in KEY_LOW..KEY_LOW + KEY_COUNT {
            if !is_black(n) {
                continue;
            }
            let below = whites.iter().position(|w| *w == n - 1).unwrap_or(0);
            let r = Rect::new(left + (below as f32 + 1.0) * ww - ww * 0.3, KEY_Y, ww * 0.6, KEY_H * 0.6);
            blacks.push((r, n));
        }
        for (r, n) in blacks {
            c.fill_rrect(r, 2.0, if held == Some(n) { SRC } else { BLACK_KEY });
            self.hits.push((r, Act::Key(n)));
        }
        let _ = clip;
    }
}

fn mod_target(a: Act) -> bool {
    matches!(a, Act::Knob(col, _, f) if mod_param(col, f).is_some())
}

fn visible(r: Rect, clip: Rect) -> Option<Rect> {
    let v = r.intersect(&clip);
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

impl SynthUi {
    pub fn draw(&mut self, c: &mut Canvas) {
        self.g = self.shared.snapshot();
        self.hits.clear();
        c.clear(BG);
        self.header(c);
        for col in [Column::Source, Column::Proc, Column::Mod] {
            self.column(c, col);
        }
        self.keyboard(c);
        // A modulation drag in progress.
        if let Drag::Pin { src } = self.drag {
            let _ = src;
            c.line(self.pin_at(src).0, self.pin_at(src).1, self.mouse.0, self.mouse.1, 2.0, MOD);
            c.fill_circle(self.mouse.0, self.mouse.1, 4.0, MOD);
        }
        self.logic.hits = self
            .hits
            .iter()
            .filter_map(|(r, a)| match a {
                Act::Param(id) => {
                    let stepped = self.logic.vals.shown(id).is_some_and(|s| s.stepped);
                    Some(Hit { id, r: *r, stepped })
                }
                _ => None,
            })
            .collect();
    }

    /// Where a modulator's pin is on screen now (for the line being dragged).
    fn pin_at(&self, src: usize) -> (f32, f32) {
        let mut y = BODY_TOP - self.scroll[2];
        for i in 0..src.min(self.g.n_mod) {
            y += self.card_h(Column::Mod, i) + 8.0;
        }
        (COL_X[2] + COL_W - 8.0 - 80.0, y + 14.0)
    }

    fn knob_drag(&mut self, col: Column, i: usize, f: Field, n: f32) {
        let r = range(&self.g, col, i, f);
        let c = put(&self.g, col, i, f, from_norm(n, r));
        self.edit(c);
    }

    fn press(&mut self, a: Act, x: f32, y: f32, right: bool, dbl: bool) -> bool {
        match a {
            Act::Param(_) => {
                self.logic.down(x, y, right, dbl && !right)
            }
            Act::Knob(col, i, f) => {
                if dbl {
                    let d = plain(&fresh(&self.g, col, i), col, 0, f);
                    let c = put(&self.g, col, i, f, d);
                    self.edit(c);
                } else if !right {
                    let n0 = to_norm(plain(&self.g, col, i, f), range(&self.g, col, i, f));
                    self.drag = Drag::Knob { col, i, f, y0: y, n0 };
                }
                true
            }
            Act::Chip(col, i, f) => cycle(&self.g, col, i, f, right).is_some_and(|c| self.edit(c)),
            Act::Freeze(col, i) => self.edit(Command::ToggleFreeze(col, i)),
            Act::Remove(col, i) => self.edit(Command::Remove(col, i)),
            Act::Move(col, i, down) => {
                let to = if down { i + 1 } else { i.saturating_sub(1) };
                to < self.g.count(col) && self.edit(Command::Move(col, i, to))
            }
            Act::Add(col, kind) => {
                if self.g.count(col) >= MAX_NODES {
                    return false;
                }
                let c = match col {
                    Column::Source => Command::AddSource(if kind == 0 { Source::osc() } else { Source::noise(Noise::White) }),
                    Column::Proc => Command::AddProc(match kind {
                        0 => Proc::filter(Filter::Lp24),
                        1 => Proc::effect(ProcKind::Drive),
                        2 => Proc::effect(ProcKind::Crush),
                        _ => Proc::effect(ProcKind::Width),
                    }),
                    Column::Mod => Command::AddMod(match kind {
                        0 => Modulator::lfo(),
                        1 => Modulator::env(),
                        2 => Modulator::of(ModKind::Macro),
                        3 => Modulator::of(ModKind::Velocity),
                        _ => Modulator::of(ModKind::Key),
                    }),
                };
                let ok = self.edit(c);
                if ok {
                    // Show the new card.
                    self.scroll[col_of(col)] = f32::MAX;
                }
                ok
            }
            Act::Pin(src) => {
                self.drag = Drag::Pin { src };
                true
            }
            Act::Amount(route, x0, w) => {
                self.drag = Drag::Amount { route, x0, w };
                self.set_amount(route, x0, w, x);
                true
            }
            Act::RouteDel(r) => self.edit(Command::Disconnect(r)),
            Act::Key(n) => {
                self.shared.press(n);
                self.held = Some(n);
                true
            }
            Act::Random => {
                let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
                self.shared.set(randomize(seed));
                self.g = self.shared.snapshot();
                self.scroll = [0.0; 3];
                true
            }
            Act::Vibe => {
                let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
                let word = VIBE_WORDS[self.vibe % VIBE_WORDS.len()];
                self.vibe += 1;
                if let Some(g) = vibe(word, seed) {
                    self.shared.set(g);
                    self.g = self.shared.snapshot();
                    self.scroll = [0.0; 3];
                }
                true
            }
            Act::Init => {
                self.shared.set(Graph::default());
                self.g = self.shared.snapshot();
                self.scroll = [0.0; 3];
                true
            }
        }
    }

    fn set_amount(&mut self, route: usize, x0: f32, w: f32, x: f32) {
        let Some(mut r) = self.g.routes().get(route).copied() else { return };
        let a = ((x - x0) / w * 2.0 - 1.0).clamp(-1.0, 1.0);
        r.amount = if a.abs() < 0.03 { 0.0 } else { a };
        self.edit(Command::Connect(r));
    }

    pub fn down(&mut self, x: f32, y: f32, right: bool, dbl: bool) -> bool {
        self.mouse = (x, y);
        match self.at(x, y) {
            Some(a) => self.press(a, x, y, right, dbl),
            None => false,
        }
    }

    pub fn moved(&mut self, x: f32, y: f32, shift: bool) -> bool {
        self.mouse = (x, y);
        if self.logic.dragging() {
            return self.logic.moved(x, y, shift);
        }
        match self.drag {
            Drag::Knob { col, i, f, y0, n0 } => {
                self.knob_drag(col, i, f, os_panel::dragged(n0, y0 - y, shift));
                true
            }
            Drag::Amount { route, x0, w } => {
                self.set_amount(route, x0, w, x);
                true
            }
            Drag::Pin { .. } => true,
            Drag::None => {
                if let Some(h) = self.held {
                    if let Some(Act::Key(n)) = self.at(x, y).filter(|a| *a != Act::Key(h)) {
                        self.shared.release(h);
                        self.shared.press(n);
                        self.held = Some(n);
                        return true;
                    }
                    return false;
                }
                let now = self.at(x, y);
                std::mem::replace(&mut self.hover, now) != now
            }
        }
    }

    pub fn up(&mut self, x: f32, y: f32) -> bool {
        let mut changed = self.logic.up();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Pin { src } => {
                if let Some((col, node, param)) = match self.at(x, y) {
                    Some(Act::Knob(col, node, f)) => mod_param(col, f).map(|p| (col, node, p)),
                    _ => None,
                } {
                    self.edit(Command::Connect(Route { on: true, src: src as u8, col, node: node as u8, param, amount: 0.5 }));
                }
                changed = true;
            }
            Drag::None => {}
            _ => changed = true,
        }
        if let Some(n) = self.held.take() {
            self.shared.release(n);
            changed = true;
        }
        changed
    }

    pub fn wheel(&mut self, x: f32, y: f32, notches: f32, shift: bool) -> bool {
        match self.at(x, y) {
            Some(Act::Param(_)) => self.logic.wheel(x, y, notches, shift),
            Some(Act::Knob(col, i, f)) => {
                let n = to_norm(plain(&self.g, col, i, f), range(&self.g, col, i, f));
                self.knob_drag(col, i, f, n + notches * if shift { 0.002 } else { 0.02 });
                true
            }
            _ => {
                for ci in 0..3 {
                    if x >= COL_X[ci] - 2.0 && x <= COL_X[ci] + COL_W + 4.0 && (BODY_TOP..=BODY_BOTTOM).contains(&y) {
                        self.scroll[ci] = (self.scroll[ci] - notches * 48.0).max(0.0);
                        return true;
                    }
                }
                false
            }
        }
    }
}

impl App for SynthUi {
    fn size(&self) -> (u32, u32) {
        (W, H)
    }

    fn paint(&mut self, c: &mut Canvas) {
        self.draw(c);
    }

    fn event(&mut self, ev: &Event) -> bool {
        match *ev {
            Event::Down { x, y, right, dbl, .. } => self.down(x, y, right, dbl),
            Event::Move { x, y, shift } => self.moved(x, y, shift),
            Event::Up => {
                let (x, y) = self.mouse;
                self.up(x, y)
            }
            Event::Wheel { x, y, notches, shift } => self.wheel(x, y, notches, shift),
            Event::Leave => {
                if self.drag == Drag::None && !self.logic.dragging() {
                    return std::mem::take(&mut self.hover).is_some();
                }
                false
            }
        }
    }

    fn tick(&mut self) -> bool {
        // Values the host changed show too; the meters move.
        self.logic.settle();
        true
    }
}

/// The editor of an Eros Synth instance.
pub fn new(params: Arc<SynthParams>, shared: Arc<Shared>) -> AppEditor {
    AppEditor::new((W, H), Arc::new(move |ctx| Box::new(SynthUi::new(params.clone(), shared.clone(), Some(ctx)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nice_plug::prelude::Params;
    use os_dsp::lego::Lego;

    fn ui() -> SynthUi {
        let params = Arc::new(SynthParams::default());
        let shared = Arc::new(Shared::new(params.graph.clone()));
        shared.load_text();
        let mut ui = SynthUi::new(params, shared, None);
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        ui.draw(&mut c);
        ui
    }

    fn redraw(ui: &mut SynthUi) {
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        ui.draw(&mut c);
    }

    fn find(ui: &SynthUi, f: impl Fn(&Act) -> bool) -> Rect {
        ui.hits.iter().find(|(_, a)| f(a)).unwrap_or_else(|| panic!("no such control")).0
    }

    fn click_on(ui: &mut SynthUi, f: impl Fn(&Act) -> bool) {
        let r = find(ui, f);
        ui.down(r.cx(), r.cy(), false, false);
        ui.up(r.cx(), r.cy());
        redraw(ui);
    }

    #[test]
    fn every_host_parameter_has_a_control_and_nothing_leaves_the_window() {
        let ui = ui();
        let params = SynthParams::default();
        for (id, _, _) in params.param_map() {
            assert!(ui.hits.iter().any(|(_, a)| matches!(a, Act::Param(p) if *p == id)), "no control for {id}");
        }
        for (r, a) in &ui.hits {
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= W as f32 && r.bottom() <= H as f32, "{a:?} {r:?}");
        }
        // No two controls on top of each other (keys excepted: black keys sit over white ones).
        for (i, (a, x)) in ui.hits.iter().enumerate() {
            for (b, y) in &ui.hits[i + 1..] {
                if matches!(x, Act::Key(_)) || matches!(y, Act::Key(_)) {
                    continue;
                }
                assert!(a.intersect(b).is_empty() || a.intersect(b).w < 1.0 || a.intersect(b).h < 1.0, "{x:?} overlaps {y:?}");
            }
        }
    }

    #[test]
    fn adding_a_block_a_chip_a_freeze_and_a_remove_edit_the_graph() {
        let mut u = ui();
        let (s0, p0) = (u.g.n_src, u.g.n_proc);
        click_on(&mut u, |a| *a == Act::Add(Column::Source, 0));
        assert_eq!(u.g.n_src, s0 + 1);
        click_on(&mut u, |a| *a == Act::Add(Column::Proc, 1));
        assert_eq!(u.g.n_proc, p0 + 1);
        let w = u.g.sources[0].wave;
        click_on(&mut u, |a| *a == Act::Chip(Column::Source, 0, Field::Wave));
        assert_ne!(u.g.sources[0].wave, w);
        click_on(&mut u, |a| *a == Act::Freeze(Column::Source, 0));
        assert!(!u.g.sources[0].on);
        click_on(&mut u, |a| *a == Act::Remove(Column::Proc, 1));
        assert_eq!(u.g.n_proc, p0);
        // The engine hears it too.
        let mut e = Lego::new(48000.0);
        u.shared.deliver(&mut e);
        assert_eq!(e.graph.n_src, s0 + 1);
        assert!(!e.graph.sources[0].on);
    }

    #[test]
    fn dragging_a_knob_changes_the_value_and_a_double_click_resets_it() {
        let mut u = ui();
        let r = find(&u, |a| *a == Act::Knob(Column::Source, 0, Field::Level));
        let before = u.g.sources[0].level;
        u.down(r.cx(), r.cy(), false, false);
        u.moved(r.cx(), r.cy() + 40.0, false);
        u.up(r.cx(), r.cy() + 40.0);
        assert!(u.g.sources[0].level < before - 0.1, "{} vs {before}", u.g.sources[0].level);
        redraw(&mut u);
        let r = find(&u, |a| *a == Act::Knob(Column::Source, 0, Field::Level));
        u.down(r.cx(), r.cy(), false, true);
        u.up(r.cx(), r.cy());
        assert!((u.g.sources[0].level - before).abs() < 1e-4);
        // The wheel.
        redraw(&mut u);
        let r = find(&u, |a| *a == Act::Knob(Column::Proc, 0, Field::Main));
        let c0 = u.g.procs[0].main;
        u.wheel(r.cx(), r.cy(), -3.0, false);
        assert!(u.g.procs[0].main < c0);
    }

    #[test]
    fn dragging_a_modulator_pin_onto_a_knob_makes_a_route_whose_amount_a_bar_sets() {
        let mut u = ui();
        click_on(&mut u, |a| *a == Act::Add(Column::Mod, 0));
        assert_eq!(u.g.n_mod, 1);
        let pin = find(&u, |a| *a == Act::Pin(0));
        let knob = find(&u, |a| *a == Act::Knob(Column::Proc, 0, Field::Main));
        u.down(pin.cx(), pin.cy(), false, false);
        u.moved(knob.cx(), knob.cy(), false);
        u.up(knob.cx(), knob.cy());
        redraw(&mut u);
        assert_eq!(u.g.n_route, 1);
        let r = u.g.routes()[0];
        assert_eq!((r.col, r.node, r.param, r.src), (Column::Proc, 0, os_dsp::lego::P_MAIN, 0));
        // Drag the bar to its right end.
        let bar = find(&u, |a| matches!(a, Act::Amount(0, _, _)));
        u.down(bar.x + 1.0, bar.cy(), false, false);
        u.moved(bar.right() + 20.0, bar.cy(), false);
        u.up(bar.right(), bar.cy());
        assert!(u.g.routes()[0].amount > 0.95);
        redraw(&mut u);
        click_on(&mut u, |a| *a == Act::RouteDel(0));
        assert_eq!(u.g.n_route, 0);
        // A pin dropped on empty space makes nothing.
        let pin = find(&u, |a| *a == Act::Pin(0));
        u.down(pin.cx(), pin.cy(), false, false);
        u.up(5.0, 5.0);
        assert_eq!(u.g.n_route, 0);
    }

    #[test]
    fn the_vibe_button_makes_a_graph_from_the_next_word() {
        let mut u = ui();
        click_on(&mut u, |a| *a == Act::Vibe);
        assert_eq!(u.g.name, VIBE_WORDS[0]);
        click_on(&mut u, |a| *a == Act::Vibe);
        assert_eq!(u.g.name, VIBE_WORDS[1]);
        let mut e = Lego::new(48000.0);
        u.shared.deliver(&mut e);
        assert_eq!(e.graph.n_src, u.g.n_src);
    }

    #[test]
    fn the_keyboard_plays_and_the_column_scrolls() {
        let mut u = ui();
        let k = find(&u, |a| *a == Act::Key(60));
        u.down(k.cx(), k.cy(), false, false);
        assert!(u.shared.keys_on.load(std::sync::atomic::Ordering::Relaxed) >> (60 - KEY_LOW) & 1 == 1);
        u.up(k.cx(), k.cy());
        assert!(u.shared.keys_off.load(std::sync::atomic::Ordering::Relaxed) >> (60 - KEY_LOW) & 1 == 1);
        let mut e = Lego::new(48000.0);
        u.shared.keys(&mut e);
        assert_eq!(e.active_voices(), 1, "the key sounded a note (now in its release)");
        for _ in 0..12 {
            click_on(&mut u, |a| *a == Act::Add(Column::Source, 0));
        }
        assert!(u.content[0] > BODY_BOTTOM - BODY_TOP);
        u.wheel(COL_X[0] + 5.0, BODY_TOP + 5.0, 1.0, false);
        redraw(&mut u);
        assert!(u.scroll[0] >= 0.0);
        u.wheel(COL_X[0] + 5.0, BODY_TOP + 5.0, -3.0, false);
        assert!(u.scroll[0] > 40.0);
        redraw(&mut u);
        for (r, a) in &u.hits {
            if let Act::Knob(Column::Source, ..) = a {
                assert!(r.y >= BODY_TOP - 1.0 && r.bottom() <= BODY_BOTTOM + 1.0, "{r:?}");
            }
        }
    }

    #[test]
    fn a_random_graph_is_valid_and_every_seed_sounds() {
        for seed in 1..40u64 {
            let g = randomize(seed);
            assert!(g.n_src >= 1 && g.n_proc >= 1 && g.n_mod == 2 && g.n_route == 2);
            let (back, skipped) = Graph::from_text(&g.to_text());
            assert_eq!((skipped, back.n_src, back.n_route), (0, g.n_src, g.n_route));
            let mut e = Lego::new(48000.0);
            e.set_graph(&g);
            e.note_on(60, 0.8);
            let (mut l, mut r) = (vec![0.0; 4800], vec![0.0; 4800]);
            e.render(&mut l, &mut r);
            assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 4.0), "seed {seed}");
            assert!(l.iter().map(|v| v * v).sum::<f32>() > 1e-4, "seed {seed} is silent");
        }
    }

    #[test]
    fn the_picture_is_not_blank() {
        let mut u = ui();
        let g = randomize(7);
        u.shared.set(g);
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        u.draw(&mut c);
        let mut px = vec![0u32; (W * H) as usize];
        c.copy_to_xrgb(&mut px);
        let colors: std::collections::HashSet<u32> = px.iter().copied().collect();
        assert!(colors.len() > 20);
        if let Some(path) = std::env::var_os("EROS_SYNTH_PICTURE") {
            let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
            std::fs::write(path, bytes).unwrap();
        }
    }
}
