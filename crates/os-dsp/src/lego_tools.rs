// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Synth's tools around the graph: resynthesis (an audio clip to an additive `.esynth`), modules (`.emodule`: a
//! few blocks with the routes between them, to paste into another graph), bundles (`.esbundle`: several files in one),
//! rhythm patterns (`.erythm`, with a simple arpeggiator) and the keyword "Vibe" generator (words to a graph; there is
//! no learned model in it, only a table of what each word asks for).

use crate::lego::*;
use crate::pitch;
use crate::synth::{Adsr, Filter, LfoShape, Noise, Wave};

// ---------------------------------------------------------------------------------------------------------------
// Resynthesis

/// What [`resynth`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub graph: Graph,
    /// The clip's pitch (Hz).
    pub hz: f64,
    /// Strength of harmonics 1..=16 relative to the strongest.
    pub harmonics: [f32; HARMONICS],
    /// Attack, decay, sustain level, release of the clip's loudness.
    pub adsr: Adsr,
}

fn frame_rms(x: &[f32], hop: usize) -> Vec<f32> {
    x.chunks(hop).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).collect()
}

/// An additive graph that sounds like `samples` (mono): its pitch, the strength of its first 16 harmonics, a loudness
/// envelope, a little noise for what is not harmonic, and a suggested category. `None` for a clip that is silent, too
/// short (under 0.1 s) or has no pitch.
pub fn resynth(samples: &[f32], rate: u32) -> Option<Found> {
    let rate_f = rate as f32;
    if samples.len() < (rate / 10) as usize {
        return None;
    }
    let hop = (rate / 100).max(1) as usize;
    let env = frame_rms(samples, hop);
    let peak = env.iter().copied().fold(0.0f32, f32::max);
    if peak < 1e-4 {
        return None;
    }
    let at_peak = env.iter().position(|v| *v >= peak * 0.99)?;
    // Pitch from a window just after the peak.
    let w0 = (at_peak * hop).min(samples.len().saturating_sub(4096));
    let win = &samples[w0..(w0 + 4096).min(samples.len())];
    let hz = pitch::yin(win, rate)?;
    if !(20.0..4000.0).contains(&hz) {
        return None;
    }
    // Harmonics from a Hann-windowed FFT of the same part.
    const N: usize = 16384;
    let mut re = vec![0.0f64; N];
    let mut im = vec![0.0f64; N];
    let seg = &samples[w0..(w0 + N).min(samples.len())];
    for (i, v) in seg.iter().enumerate() {
        let hann = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / seg.len() as f64).cos();
        re[i] = f64::from(*v) * hann;
    }
    crate::analysis::fft(&mut re, &mut im);
    let mag: Vec<f64> = (0..N / 2).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt()).collect();
    let bin = f64::from(rate) / N as f64;
    let mut h = [0.0f32; HARMONICS];
    let mut harmonic_energy = 0.0f64;
    for (k, slot) in h.iter_mut().enumerate() {
        let centre = hz * (k + 1) as f64;
        if centre >= f64::from(rate) * 0.45 {
            break;
        }
        let (lo, hi) = (((centre * 0.97) / bin) as usize, (((centre * 1.03) / bin) as usize + 1).min(N / 2 - 1));
        let m = mag[lo..=hi].iter().copied().fold(0.0, f64::max);
        harmonic_energy += m * m;
        *slot = m as f32;
    }
    let top = h.iter().copied().fold(0.0f32, f32::max);
    if top <= 0.0 {
        return None;
    }
    for v in &mut h {
        *v /= top;
    }
    let total: f64 = mag.iter().map(|m| m * m).sum();
    let residual = (1.0 - harmonic_energy / total.max(1e-12)).clamp(0.0, 1.0) as f32;
    // Envelope.
    let hop_s = hop as f32 / rate_f;
    let last = env.iter().rposition(|v| *v >= peak * 0.05).unwrap_or(env.len() - 1).max(at_peak + 1).min(env.len() - 1);
    let attack = (at_peak as f32 * hop_s).clamp(0.002, 4.0);
    let mid = (at_peak + last.saturating_sub(at_peak) / 2).min(env.len() - 1);
    let sustain = (env[mid] / peak).clamp(0.0, 1.0);
    let decay = env[at_peak.min(last)..=last].iter().position(|v| *v <= peak * (sustain + 0.1).min(1.0)).map_or(0.2, |p| p as f32 * hop_s).clamp(0.02, 4.0);
    let tail_from = (last as f32 - last.saturating_sub(at_peak) as f32 * 0.2) as usize;
    let release = ((env.len() - tail_from.min(env.len() - 1)) as f32 * hop_s).clamp(0.02, 6.0).max((env.len() - 1 - last) as f32 * hop_s);
    let adsr = Adsr { attack, decay, sustain, release };
    // A graph: an additive oscillator, noise for what is not a harmonic, a gentle low-pass at the spectrum's centroid.
    let mut g = Graph::empty(format!("Resynth {}", pitch::note_name(pitch::note_of(hz))));
    let mut o = Source::osc();
    o.wave = Wave::Additive;
    o.harmonics = h;
    o.level = 0.8;
    g.apply(Command::AddSource(o));
    if residual > 0.15 {
        let mut n = Source::noise(Noise::Pink);
        n.level = (residual * 0.5).min(0.3);
        g.apply(Command::AddSource(n));
    }
    let centroid = {
        let (mut num, mut den) = (0.0f64, 0.0f64);
        for (k, m) in mag.iter().enumerate().skip(1) {
            num += k as f64 * bin * m;
            den += m;
        }
        (num / den.max(1e-12)) as f32
    };
    let mut f = Proc::filter(Filter::Lp12);
    f.main = (centroid * 8.0).clamp(1500.0, 18000.0);
    f.reso = 0.1;
    g.apply(Command::AddProc(f));
    g.master.amp = adsr;
    g.category = if attack > 0.2 {
        1
    } else if sustain < 0.15 && decay < 0.6 {
        2
    } else if hz < 130.0 {
        4
    } else {
        0
    };
    g.clamp();
    Some(Found { graph: g, hz, harmonics: h, adsr })
}

// ---------------------------------------------------------------------------------------------------------------
// Modules

const MODULE_HEADER: &str = "# Eros Synth module (.emodule)\n";

/// The blocks `picked` (column, index) with the routes among them, as a small graph.
pub fn module_of(g: &Graph, picked: &[(Column, usize)]) -> Graph {
    let mut m = Graph::empty("Module".into());
    let order = |col: Column| -> Vec<usize> { picked.iter().filter(|(c, i)| *c == col && *i < g.count(col)).map(|(_, i)| *i).collect() };
    let (ss, ps, ms) = (order(Column::Source), order(Column::Proc), order(Column::Mod));
    let at = |v: &[usize], i: usize| v.iter().position(|x| *x == i);
    for i in &ss {
        let mut s = g.sources[*i];
        s.fm_from = if s.fm_from >= 0 { at(&ss, s.fm_from as usize).map_or(-1, |k| k as i8) } else { -1 };
        m.apply(Command::AddSource(s));
    }
    for i in &ps {
        m.apply(Command::AddProc(g.procs[*i]));
    }
    for i in &ms {
        m.apply(Command::AddMod(g.mods[*i]));
    }
    for r in g.routes() {
        let (Some(src), dest) = (at(&ms, r.src as usize), if r.col == Column::Source { at(&ss, r.node as usize) } else if r.col == Column::Proc { at(&ps, r.node as usize) } else { None }) else { continue };
        if let Some(node) = dest {
            m.apply(Command::Connect(Route { src: src as u8, node: node as u8, ..*r }));
        }
    }
    m
}

/// A module as `.emodule` text.
pub fn module_text(m: &Graph) -> String {
    format!("{MODULE_HEADER}{}", m.to_text())
}

/// Reads `.emodule` text.
pub fn module_from_text(text: &str) -> Option<Graph> {
    let body = text.strip_prefix(MODULE_HEADER)?;
    let (g, _) = Graph::from_text(body);
    Some(g)
}

/// Adds a module's blocks and routes to `g`; false (and `g` unchanged) when they do not fit.
pub fn insert_module(g: &mut Graph, m: &Graph) -> bool {
    if g.n_src + m.n_src > MAX_NODES || g.n_proc + m.n_proc > MAX_NODES || g.n_mod + m.n_mod > MAX_NODES || g.n_route + m.n_route > MAX_ROUTES {
        return false;
    }
    let (bs, bp, bm) = (g.n_src, g.n_proc, g.n_mod);
    for s in &m.sources[..m.n_src] {
        let mut s = *s;
        if s.fm_from >= 0 {
            s.fm_from += bs as i8;
        }
        g.apply(Command::AddSource(s));
    }
    for p in &m.procs[..m.n_proc] {
        g.apply(Command::AddProc(*p));
    }
    for x in &m.mods[..m.n_mod] {
        g.apply(Command::AddMod(*x));
    }
    for r in m.routes() {
        let base = if r.col == Column::Source { bs } else { bp };
        g.apply(Command::Connect(Route { src: r.src + bm as u8, node: r.node + base as u8, ..*r }));
    }
    true
}

// ---------------------------------------------------------------------------------------------------------------
// Bundles

const MAGIC: &[u8; 8] = b"ESBUNDLE";

/// Several named files in one (`.esbundle`): "ESBUNDLE", a count, then each name and content, length-prefixed.
pub fn bundle_pack(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend((files.len() as u32).to_le_bytes());
    for (name, data) in files {
        out.extend((name.len() as u16).to_le_bytes());
        out.extend(name.as_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
    }
    out
}

/// The files of a bundle; `None` when it is not one or is cut short.
pub fn bundle_unpack(bytes: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        if b.len() < n {
            return None;
        }
        let (h, t) = b.split_at(n);
        *b = t;
        Some(h)
    }
    let mut b = bytes.strip_prefix(MAGIC.as_slice())?;
    let count = u32::from_le_bytes(take(&mut b, 4)?.try_into().ok()?) as usize;
    let mut files = Vec::new();
    for _ in 0..count.min(10_000) {
        let n = u16::from_le_bytes(take(&mut b, 2)?.try_into().ok()?) as usize;
        let name = String::from_utf8(take(&mut b, n)?.to_vec()).ok()?;
        let len = u32::from_le_bytes(take(&mut b, 4)?.try_into().ok()?) as usize;
        files.push((name, take(&mut b, len)?.to_vec()));
    }
    Some(files)
}

// ---------------------------------------------------------------------------------------------------------------
// Rhythm patterns

/// One note of a pattern: its start and length in steps, the key and the velocity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub step: f32,
    pub len: f32,
    pub key: u8,
    pub vel: f32,
}

/// A pattern of notes over `steps` sixteenth notes (`.erythm`).
#[derive(Debug, Clone, PartialEq)]
pub struct Rhythm {
    pub steps: u32,
    pub hits: Vec<Hit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArpMode {
    Up,
    Down,
    UpDown,
}

impl Rhythm {
    /// An arpeggio of `keys` (sorted by pitch), one note per step (`gate`: the fraction of the step it lasts).
    pub fn arp(keys: &[u8], mode: ArpMode, steps: u32, gate: f32) -> Rhythm {
        let mut k = keys.to_vec();
        k.sort_unstable();
        let order: Vec<u8> = match mode {
            ArpMode::Up => k,
            ArpMode::Down => k.into_iter().rev().collect(),
            ArpMode::UpDown => {
                let mut o = k.clone();
                o.extend(k.iter().rev().skip(1).take(k.len().saturating_sub(2)));
                o
            }
        };
        let hits = if order.is_empty() { Vec::new() } else { (0..steps).map(|s| Hit { step: s as f32, len: gate.clamp(0.05, 1.0), key: order[s as usize % order.len()], vel: if s % 4 == 0 { 0.9 } else { 0.7 } }).collect() };
        Rhythm { steps, hits }
    }

    pub fn to_text(&self) -> String {
        let mut t = format!("# Eros Synth rhythm (.erythm)\nformat = 1\nsteps = {}\n", self.steps);
        for h in &self.hits {
            t += &format!("note = {} {} {} {}\n", h.step, h.len, h.key, h.vel);
        }
        t
    }

    pub fn from_text(text: &str) -> Option<Rhythm> {
        let mut r = Rhythm { steps: 0, hits: Vec::new() };
        let mut ok = false;
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let (k, v) = line.split_once('=')?;
            let v = v.trim();
            match k.trim() {
                "format" => ok = v == "1",
                "steps" => r.steps = v.parse().ok()?,
                "note" => {
                    let w: Vec<&str> = v.split_whitespace().collect();
                    if w.len() != 4 {
                        return None;
                    }
                    r.hits.push(Hit { step: w[0].parse().ok()?, len: w[1].parse().ok()?, key: w[2].parse().ok()?, vel: w[3].parse().ok()? });
                }
                _ => {}
            }
        }
        (ok && r.steps > 0).then_some(r)
    }

    /// Plays the pattern `bars` times through `engine` (offline): (left, right).
    pub fn render(&self, engine: &mut Lego, rate: f32, bpm: f32, bars: u32) -> (Vec<f32>, Vec<f32>) {
        engine.set_tempo(bpm);
        let step = (rate * 60.0 / bpm / 4.0) as usize;
        let total = step * self.steps as usize * bars as usize;
        let (mut l, mut r) = (vec![0.0f32; total], vec![0.0f32; total]);
        let mut events: Vec<(usize, bool, u8, f32)> = Vec::new();
        for b in 0..bars as usize {
            for h in &self.hits {
                let on = (b * self.steps as usize) as f32 * step as f32 + h.step * step as f32;
                events.push((on as usize, true, h.key, h.vel));
                events.push(((on + h.len * step as f32) as usize, false, h.key, 0.0));
            }
        }
        events.sort_by_key(|e| (e.0, e.1));
        let mut at = 0;
        for (t, on, key, vel) in events {
            let t = t.min(total);
            if t > at {
                engine.render(&mut l[at..t], &mut r[at..t]);
                at = t;
            }
            if on {
                engine.note_on(key, vel);
            } else {
                engine.note_off(key);
            }
        }
        if at < total {
            engine.render(&mut l[at..], &mut r[at..]);
        }
        (l, r)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Vibe

/// Words the generator knows (English and Portuguese), for the editor to offer.
pub const VIBE_WORDS: &[&str] = &["warm pad", "dark lead", "bright pluck", "fm bell", "wide evolving pad", "dirty lead", "noise sweep", "soft keys"];

fn has(words: &[String], any: &[&str]) -> bool {
    words.iter().any(|w| any.iter().any(|a| w.starts_with(a)))
}

/// A graph from a few words ("warm evolving pad"): each word that is known moves the sound that way; the same words
/// and seed give the same graph. Unknown words are ignored. `None` when no word is known.
pub fn vibe(prompt: &str, seed: u64) -> Option<Graph> {
    let words: Vec<String> = prompt.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
    let warm = has(&words, &["warm", "quent", "soft", "suav", "mole"]);
    let dark = has(&words, &["dark", "escur", "deep", "profund"]);
    let bright = has(&words, &["bright", "brilh", "shiny", "airy", "claro"]);
    let wide = has(&words, &["wide", "larg", "lush", "big", "enorm"]);
    let evolving = has(&words, &["evolv", "mov", "morph", "sweep", "anim"]);
    let dirty = has(&words, &["dirt", "sujo", "suja", "crunch", "grit", "lofi", "crush"]);
    let pad = has(&words, &["pad", "atmos", "ambi", "string", "cord"]);
    let lead = has(&words, &["lead", "solo", "melod"]);
    let pluck = has(&words, &["pluck", "pizz", "mallet", "harp", "stab"]);
    let bell = has(&words, &["bell", "sino", "metal", "glass", "vidro", "fm"]);
    let keys = has(&words, &["key", "tecl", "piano", "organ", "orgao", "órgão"]);
    let noise = has(&words, &["noise", "ruid", "sfx", "wind", "vento", "riser"]);
    if !(warm || dark || bright || wide || evolving || dirty || pad || lead || pluck || bell || keys || noise) {
        return None;
    }
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut r = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u64 << 24) as f32
    };
    let mut g = Graph::empty(prompt.trim().chars().take(32).collect());
    g.category = if pad { 1 } else if pluck { 2 } else if keys { 3 } else if noise { 6 } else { 0 };
    // Oscillators.
    let mut o = Source::osc();
    o.wave = if bell { Wave::Sine } else if warm || pad || keys { Wave::Triangle } else if bright || lead { Wave::Saw } else { Wave::Pulse };
    if pad || wide || lead {
        o.unison = if wide { 5 } else { 3 };
        o.detune = 8.0 + r() * 10.0;
        o.spread = if wide { 1.0 } else { 0.6 };
    }
    g.apply(Command::AddSource(o));
    if pad || wide || dirty || lead {
        let mut o2 = o;
        o2.wave = if dirty { Wave::Pulse } else { Wave::Saw };
        o2.semi = if pad { 12.0 } else { 0.0 };
        o2.cents = 4.0 + r() * 6.0;
        o2.level = 0.5;
        g.apply(Command::AddSource(o2));
    }
    if bell {
        let mut m = Source::osc();
        m.wave = Wave::Sine;
        m.semi = [7.0, 12.0, 19.0][(r() * 3.0) as usize % 3];
        m.level = 0.0;
        m.out = Pin::Direct;
        g.apply(Command::AddSource(m));
        g.sources[0].fm_from = 1;
        g.sources[0].fm_amt = 1.2 + r();
    }
    if noise || dirty {
        let mut n = Source::noise(if noise { Noise::White } else { Noise::Pink });
        n.level = if noise { 0.5 } else { 0.08 };
        g.apply(Command::AddSource(n));
    }
    // Filter.
    let mut f = Proc::filter(if noise { Filter::Band } else { Filter::Lp24 });
    f.main = if dark { 500.0 + r() * 400.0 } else if bright { 9000.0 + r() * 5000.0 } else if warm { 1200.0 + r() * 800.0 } else { 3500.0 };
    f.reso = if noise { 0.5 } else { 0.15 + r() * 0.2 };
    g.apply(Command::AddProc(f));
    if dirty {
        let mut c = Proc::effect(ProcKind::Crush);
        c.main = 7.0 + r() * 3.0;
        c.mix = 0.5;
        g.apply(Command::AddProc(c));
        let mut d = Proc::effect(ProcKind::Drive);
        d.main = 0.6;
        g.apply(Command::AddProc(d));
    }
    if wide {
        let mut w = Proc::effect(ProcKind::Width);
        w.main = 1.6;
        w.chain = Chain::Serial;
        w.mix = 1.0;
        g.apply(Command::AddProc(w));
    }
    // Amplitude and movement.
    g.master.amp = if pad || noise { Adsr { attack: 0.4 + r() * 0.8, decay: 0.8, sustain: 0.8, release: 1.2 + r() } } else if pluck || bell { Adsr { attack: 0.002, decay: 0.5 + r() * 0.8, sustain: 0.0, release: 0.4 } } else if keys { Adsr { attack: 0.005, decay: 0.6, sustain: 0.5, release: 0.3 } } else { Adsr { attack: 0.01, decay: 0.3, sustain: 0.8, release: 0.25 } };
    let mut env = Modulator::env();
    env.adsr = if pluck || bell { Adsr { attack: 0.001, decay: 0.3 + r() * 0.3, sustain: 0.0, release: 0.2 } } else { Adsr { attack: 0.3, decay: 1.0, sustain: 0.4, release: 1.0 } };
    g.apply(Command::AddMod(env));
    g.apply(Command::Connect(Route { on: true, src: 0, col: Column::Proc, node: 0, param: P_MAIN, amount: if pluck || bell { 0.5 } else { 0.25 } }));
    if evolving || pad || noise {
        let mut l = Modulator::lfo();
        l.rate = 0.1 + r() * 0.4;
        l.shape = LfoShape::Sine;
        g.apply(Command::AddMod(l));
        g.apply(Command::Connect(Route { on: true, src: 1, col: Column::Proc, node: 0, param: P_MAIN, amount: 0.3 }));
    }
    if lead {
        let mut l = Modulator::lfo();
        l.rate = 5.0;
        g.apply(Command::AddMod(l));
        let src = (g.n_mod - 1) as u8;
        g.apply(Command::Connect(Route { on: true, src, col: Column::Source, node: 0, param: S_CENTS, amount: 0.08 }));
    }
    g.master.softclip = if dirty { 0.7 } else { 0.2 };
    g.clamp();
    Some(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48000;

    /// A saw at `hz` with a plucked envelope.
    fn pluck(hz: f32, secs: f32) -> Vec<f32> {
        (0..(RATE as f32 * secs) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let env = (-t * 5.0).exp().min((t / 0.005).min(1.0));
                let s: f32 = (1..=10).map(|k| (std::f32::consts::TAU * hz * k as f32 * t).sin() / k as f32).sum();
                s * env * 0.3
            })
            .collect()
    }

    #[test]
    fn a_clip_becomes_an_additive_graph_with_its_pitch_harmonics_and_envelope() {
        let f = resynth(&pluck(220.0, 1.5), RATE).expect("a pitched clip");
        assert!((f.hz - 220.0).abs() < 4.0, "{}", f.hz);
        assert!((f.harmonics[0] - 1.0).abs() < 1e-6);
        assert!((f.harmonics[1] - 0.5).abs() < 0.15 && (f.harmonics[2] - 0.33).abs() < 0.15, "{:?}", &f.harmonics[..4]);
        assert!(f.adsr.attack < 0.05 && f.adsr.sustain < 0.5, "{:?}", f.adsr);
        // Played at the clip's note the graph has the clip's pitch.
        let mut e = Lego::new(48000.0);
        e.set_graph(&f.graph);
        e.note_on(57, 0.9);
        let (mut l, mut r) = (vec![0.0; 16384], vec![0.0; 16384]);
        e.render(&mut l, &mut r);
        let hz = pitch::yin(&l[4000..8096], RATE).expect("pitched output");
        assert!((hz - 220.0).abs() < 6.0, "{hz}");
        // A steady tone whose loudest frame is the last one still works.
        let steady: Vec<f32> = (0..RATE as usize / 2).map(|i| (std::f32::consts::TAU * 220.0 * i as f32 / RATE as f32).sin() * (0.2 + 0.2 * i as f32 / (RATE as f32 / 2.0))).collect();
        assert!(resynth(&steady, RATE).is_some());
        // Silence and too-short clips are refused.
        assert!(resynth(&vec![0.0; 48000], RATE).is_none());
        assert!(resynth(&pluck(220.0, 1.0)[..100], RATE).is_none());
    }

    #[test]
    fn a_module_keeps_its_routes_and_goes_into_another_graph() {
        let g = factory().into_iter().find(|g| g.n_route > 0 && g.n_mod > 0 && g.n_proc > 0).unwrap();
        let picked: Vec<(Column, usize)> = (0..g.n_src).map(|i| (Column::Source, i)).chain((0..g.n_proc).map(|i| (Column::Proc, i))).chain((0..g.n_mod).map(|i| (Column::Mod, i))).collect();
        let m = module_of(&g, &picked);
        assert_eq!((m.n_src, m.n_proc, m.n_mod, m.n_route), (g.n_src, g.n_proc, g.n_mod, g.n_route));
        let back = module_from_text(&module_text(&m)).expect("reads back");
        assert_eq!(back.to_text(), m.to_text());
        assert!(module_from_text("not a module").is_none());
        let mut host = Graph::default();
        let (s0, p0, m0) = (host.n_src, host.n_proc, host.n_mod);
        assert!(insert_module(&mut host, &m));
        assert_eq!((host.n_src, host.n_proc, host.n_mod), (s0 + g.n_src, p0 + g.n_proc, m0 + g.n_mod));
        assert!(host.routes().iter().all(|r| (r.src as usize) >= m0 && (r.node as usize) >= if r.col == Column::Source { s0 } else { p0 }));
        // A picked half: routes to blocks that are not picked are dropped.
        let only_mods = module_of(&g, &[(Column::Mod, 0)]);
        assert_eq!((only_mods.n_mod, only_mods.n_route), (1, 0));
        // A module that does not fit leaves the graph alone.
        let mut full = Graph::empty(String::new());
        for _ in 0..MAX_NODES {
            full.apply(Command::AddSource(Source::osc()));
        }
        let before = full.to_text();
        assert!(!insert_module(&mut full, &m));
        assert_eq!(full.to_text(), before);
    }

    #[test]
    fn a_bundle_round_trips_and_a_cut_one_is_refused() {
        let files = vec![("a.esynth".to_string(), b"one".to_vec()), ("b.erythm".to_string(), vec![]), ("c.emodule".to_string(), vec![0u8, 255, 7])];
        let b = bundle_pack(&files);
        assert_eq!(bundle_unpack(&b), Some(files));
        assert!(bundle_unpack(&b[..b.len() - 1]).is_none());
        assert!(bundle_unpack(b"nope").is_none());
    }

    #[test]
    fn a_rhythm_round_trips_and_an_arp_plays_its_notes() {
        let r = Rhythm::arp(&[64, 60, 67], ArpMode::UpDown, 8, 0.5);
        assert_eq!(r.hits.iter().map(|h| h.key).collect::<Vec<_>>(), [60, 64, 67, 64, 60, 64, 67, 64]);
        assert_eq!(Rhythm::from_text(&r.to_text()), Some(r.clone()));
        assert!(Rhythm::from_text("format = 2\nsteps = 4\n").is_none());
        let mut e = Lego::new(48000.0);
        e.set_graph(&Graph::default());
        let (l, _) = r.render(&mut e, 48000.0, 120.0, 1);
        assert_eq!(l.len(), 6000 * 8);
        // Every step has sound near its start.
        for s in 0..8 {
            let seg = &l[s * 6000..s * 6000 + 1500];
            assert!(seg.iter().map(|v| v * v).sum::<f32>() > 1e-3, "step {s}");
        }
        assert!(Rhythm::arp(&[], ArpMode::Up, 4, 1.0).hits.is_empty());
    }

    #[test]
    fn words_make_a_graph_that_sounds_the_way_they_say() {
        assert!(vibe("zzz qqq", 1).is_none());
        assert_eq!(vibe("warm pad", 3).unwrap().to_text(), vibe("warm pad", 3).unwrap().to_text(), "same words and seed: same graph");
        let cutoff = |g: &Graph| g.procs[0].main;
        assert!(cutoff(&vibe("dark lead", 1).unwrap()) < cutoff(&vibe("bright lead", 1).unwrap()));
        assert!(vibe("quente pad largo", 1).unwrap().procs[..vibe("quente pad largo", 1).unwrap().n_proc].iter().any(|p| p.kind == ProcKind::Width));
        let pad = vibe("pad", 1).unwrap();
        let pluck = vibe("bright pluck", 1).unwrap();
        assert!(pad.master.amp.attack > 0.3 && pluck.master.amp.attack < 0.01 && pluck.master.amp.sustain == 0.0);
        for w in VIBE_WORDS {
            let g = vibe(w, 5).unwrap_or_else(|| panic!("{w}"));
            let (back, skipped) = Graph::from_text(&g.to_text());
            assert_eq!((skipped, back.n_src), (0, g.n_src), "{w}");
            let mut e = Lego::new(48000.0);
            e.set_graph(&g);
            e.note_on(60, 0.8);
            let (mut l, mut r) = (vec![0.0; 24000], vec![0.0; 24000]);
            e.render(&mut l, &mut r);
            assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 4.0), "{w}");
            assert!(l.iter().map(|v| v * v).sum::<f32>() > 1e-3, "{w} is silent");
        }
    }
}
