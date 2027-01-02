// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros EQ engine: up to 24 bands, each a Bell, a shelf, a cut with a 6..96 dB/oct slope (Butterworth sections in
//! cascade), a notch, a band pass or a tilt; each acting on Stereo, Left, Right, Mid or Side; each optionally dynamic
//! (its gain moves with the level of what it filters). Coefficients and states are `f64` and fixed in size: nothing is
//! allocated while processing. Each Stereo band also has a Depth: on a boost it widens the boosted part and moves it
//! back (less direct sound, short decorrelated room reflections); on a cut it moves the cut from the centre to the sides
//! (at 100 % the centre is left alone). The filters are minimum-phase IIR ("Zero Latency"); a linear or natural phase mode does
//! not exist here. Written for Eros Studio from the RBJ biquad formulas and the Butterworth pole positions.

use std::f64::consts::PI;

pub const BANDS: usize = 24;
/// The most biquads one band needs: a 96 dB/oct cut is 16th order.
const SECTIONS: usize = 8;
/// Samples between coefficient updates (smoothing, dynamic bands).
const BLOCK: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bell,
    LowShelf,
    HighShelf,
    LowCut,
    HighCut,
    Notch,
    BandPass,
    Tilt,
}

impl Kind {
    pub const ALL: [Kind; 8] = [Kind::Bell, Kind::LowShelf, Kind::HighShelf, Kind::LowCut, Kind::HighCut, Kind::Notch, Kind::BandPass, Kind::Tilt];

    pub fn name(self) -> &'static str {
        ["Bell", "Low Shelf", "High Shelf", "Low Cut", "High Cut", "Notch", "Band Pass", "Tilt Shelf"][self as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Stereo,
    Left,
    Right,
    Mid,
    Side,
}

impl Place {
    pub const ALL: [Place; 5] = [Place::Stereo, Place::Left, Place::Right, Place::Mid, Place::Side];

    pub fn name(self) -> &'static str {
        ["Stereo", "Left", "Right", "Mid", "Side"][self as usize]
    }
}

/// The steepness of a cut, in dB per octave.
pub const SLOPES: [u32; 8] = [6, 12, 18, 24, 36, 48, 72, 96];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    pub on: bool,
    pub kind: Kind,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
    /// Index into [`SLOPES`] (cuts only).
    pub slope: u8,
    pub place: Place,
    /// How far the gain moves when the band's level is above the threshold: negative compresses, positive expands;
    /// 0 is a static band.
    pub dyn_range_db: f32,
    pub dyn_thresh_db: f32,
    /// 0..1: see the module comment; only for bands on Stereo.
    pub depth: f32,
}

impl Default for Band {
    fn default() -> Self {
        Band { on: false, kind: Kind::Bell, freq: 1000.0, gain_db: 0.0, q: 1.0, slope: 1, place: Place::Stereo, dyn_range_db: 0.0, dyn_thresh_db: -30.0, depth: 0.0 }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Coef {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coef {
    const THROUGH: Coef = Coef { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    /// Normalises the RBJ form (a0 divides everything).
    fn norm(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Coef {
        Coef { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }

    /// Magnitude at `f` Hz.
    fn mag(&self, f: f64, rate: f64) -> f64 {
        let w = 2.0 * PI * f / rate;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let (nr, ni) = (self.b0 + self.b1 * c1 + self.b2 * c2, -(self.b1 * s1 + self.b2 * s2));
        let (dr, di) = (1.0 + self.a1 * c1 + self.a2 * c2, -(self.a1 * s1 + self.a2 * s2));
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30)).sqrt()
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct State {
    z1: f64,
    z2: f64,
}

#[inline]
fn tick(c: &Coef, s: &mut State, x: f64) -> f64 {
    let y = c.b0 * x + s.z1;
    s.z1 = c.b1 * x - c.a1 * y + s.z2;
    s.z2 = c.b2 * x - c.a2 * y;
    y
}

/// A band's filter: a few cascaded sections.
#[derive(Debug, Clone, Copy)]
struct Chain {
    n: usize,
    c: [Coef; SECTIONS],
}

impl Chain {
    const OFF: Chain = Chain { n: 0, c: [Coef::THROUGH; SECTIONS] };

    fn mag(&self, f: f64, rate: f64) -> f64 {
        self.c[..self.n].iter().map(|c| c.mag(f, rate)).product()
    }
}

fn rbj_peak(f: f64, gain_db: f64, q: f64, rate: f64) -> Coef {
    let a = 10f64.powf(gain_db / 40.0);
    let (w, q) = (2.0 * PI * f / rate, q.max(0.05));
    let al = w.sin() / (2.0 * q);
    Coef::norm(1.0 + al * a, -2.0 * w.cos(), 1.0 - al * a, 1.0 + al / a, -2.0 * w.cos(), 1.0 - al / a)
}

fn rbj_shelf(f: f64, gain_db: f64, slope: f64, rate: f64, high: bool) -> Coef {
    let a = 10f64.powf(gain_db / 40.0);
    let w = 2.0 * PI * f / rate;
    let (cw, sw) = (w.cos(), w.sin());
    let al = sw / 2.0 * ((a + 1.0 / a) * (1.0 / slope - 1.0) + 2.0).max(0.0).sqrt();
    let t = 2.0 * a.sqrt() * al;
    if high {
        Coef::norm(a * ((a + 1.0) + (a - 1.0) * cw + t), -2.0 * a * ((a - 1.0) + (a + 1.0) * cw), a * ((a + 1.0) + (a - 1.0) * cw - t), (a + 1.0) - (a - 1.0) * cw + t, 2.0 * ((a - 1.0) - (a + 1.0) * cw), (a + 1.0) - (a - 1.0) * cw - t)
    } else {
        Coef::norm(a * ((a + 1.0) - (a - 1.0) * cw + t), 2.0 * a * ((a - 1.0) - (a + 1.0) * cw), a * ((a + 1.0) - (a - 1.0) * cw - t), (a + 1.0) + (a - 1.0) * cw + t, -2.0 * ((a - 1.0) + (a + 1.0) * cw), (a + 1.0) + (a - 1.0) * cw - t)
    }
}

/// A second-order Butterworth-family low or high pass with quality `q`.
fn rbj_pass(f: f64, q: f64, rate: f64, high: bool) -> Coef {
    let w = 2.0 * PI * f / rate;
    let (cw, al) = (w.cos(), w.sin() / (2.0 * q));
    if high {
        Coef::norm((1.0 + cw) / 2.0, -(1.0 + cw), (1.0 + cw) / 2.0, 1.0 + al, -2.0 * cw, 1.0 - al)
    } else {
        Coef::norm((1.0 - cw) / 2.0, 1.0 - cw, (1.0 - cw) / 2.0, 1.0 + al, -2.0 * cw, 1.0 - al)
    }
}

/// A first-order low or high pass (bilinear transform).
fn first_order(f: f64, rate: f64, high: bool) -> Coef {
    let k = (PI * f / rate).tan();
    let n = 1.0 + k;
    let a1 = (k - 1.0) / n;
    if high { Coef { b0: 1.0 / n, b1: -1.0 / n, b2: 0.0, a1, a2: 0.0 } } else { Coef { b0: k / n, b1: k / n, b2: 0.0, a1, a2: 0.0 } }
}

/// An `order`th-order Butterworth cut at `f`.
fn cut(f: f64, order: usize, rate: f64, high: bool, out: &mut Chain) {
    out.n = 0;
    if order % 2 == 1 {
        out.c[0] = first_order(f, rate, high);
        out.n = 1;
    }
    for k in 1..=order / 2 {
        let q = 1.0 / (2.0 * (PI * (2 * k - 1) as f64 / (2 * order) as f64).sin());
        if out.n < SECTIONS {
            out.c[out.n] = rbj_pass(f, q, rate, high);
            out.n += 1;
        }
    }
}

/// The filter of `b` at `gain_db` (the band's own, or the dynamic one) for `rate`.
fn design(b: &Band, gain_db: f64, rate: f64) -> Chain {
    let f = f64::from(b.freq).clamp(10.0, rate * 0.49);
    let q = f64::from(b.q).clamp(0.05, 40.0);
    let mut ch = Chain::OFF;
    match b.kind {
        Kind::Bell => {
            ch.c[0] = rbj_peak(f, gain_db, q, rate);
            ch.n = 1;
        }
        Kind::LowShelf | Kind::HighShelf => {
            ch.c[0] = rbj_shelf(f, gain_db, 1.0, rate, b.kind == Kind::HighShelf);
            ch.n = 1;
        }
        Kind::Tilt => {
            ch.c[0] = rbj_shelf(f, -gain_db / 2.0, 0.5, rate, false);
            ch.c[1] = rbj_shelf(f, gain_db / 2.0, 0.5, rate, true);
            ch.n = 2;
        }
        Kind::LowCut | Kind::HighCut => {
            let order = (SLOPES[usize::from(b.slope).min(SLOPES.len() - 1)] / 6) as usize;
            cut(f, order, rate, b.kind == Kind::LowCut, &mut ch);
        }
        Kind::Notch => {
            let (w, q) = (2.0 * PI * f / rate, q);
            let al = w.sin() / (2.0 * q);
            ch.c[0] = Coef::norm(1.0, -2.0 * w.cos(), 1.0, 1.0 + al, -2.0 * w.cos(), 1.0 - al);
            ch.n = 1;
        }
        Kind::BandPass => {
            let (w, q) = (2.0 * PI * f / rate, q);
            let al = w.sin() / (2.0 * q);
            ch.c[0] = Coef::norm(al, 0.0, -al, 1.0 + al, -2.0 * w.cos(), 1.0 - al);
            ch.n = 1;
        }
    }
    ch
}

/// What the band filters to decide its dynamic gain: a band pass around its frequency.
#[derive(Debug, Clone, Copy)]
struct Detector {
    c: Coef,
    s: State,
    env: f64,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    chain: Chain,
    /// Filter states for the two channels (left / mid and right / side).
    st: [[State; SECTIONS]; 2],
    det: Detector,
    /// The gain now in use (dynamic bands move it), in dB.
    now_db: f64,
}

pub struct Eq {
    rate: f64,
    pub bands: [Band; BANDS],
    slots: Box<[Slot; BANDS]>,
    /// The band being listened to alone (its band-pass), if any.
    pub solo: Option<usize>,
    pub auto_gain: bool,
    comp_db: f64,
    comp_now: f64,
    /// Output peak of the last block per channel, for the meters.
    pub peak: [f32; 2],
    /// Each band's short room reflections (a line of the mono delta), where the line writes next, and the tone of
    /// what is read.
    refl: Vec<Vec<f32>>,
    rpos: [usize; BANDS],
    rlp: [f64; BANDS],
    taps: [[usize; TAPS]; 2],
}

/// Reflection taps (milliseconds) for the left and the right: different on each side so that the reflections are
/// decorrelated, 3 to 19 ms.
const TAP_MS: [[f64; TAPS]; 2] = [[3.1, 7.3, 11.9, 17.3], [4.3, 8.9, 13.7, 19.1]];
const TAP_GAIN: [[f64; TAPS]; 2] = [[0.5, -0.35, 0.25, -0.18], [0.5, 0.35, -0.25, -0.18]];
const TAPS: usize = 4;

impl Eq {
    pub fn new(rate: f32) -> Eq {
        let det = Detector { c: Coef::THROUGH, s: State::default(), env: 0.0 };
        let slot = Slot { chain: Chain::OFF, st: [[State::default(); SECTIONS]; 2], det, now_db: 0.0 };
        let mut e = Eq { rate: f64::from(rate.max(8000.0)), bands: [Band::default(); BANDS], slots: Box::new([slot; BANDS]), solo: None, auto_gain: false, comp_db: 0.0, comp_now: 0.0, peak: [0.0; 2], refl: Vec::new(), rpos: [0; BANDS], rlp: [0.0; BANDS], taps: [[0; TAPS]; 2] };
        e.alloc_reflections();
        e.update_all();
        e
    }

    /// Sizes the reflection lines for the rate (done here, never while processing).
    fn alloc_reflections(&mut self) {
        let len = (self.rate * 0.025) as usize + 2;
        self.refl = vec![vec![0.0; len]; BANDS];
        self.rpos = [0; BANDS];
        self.rlp = [0.0; BANDS];
        for s in 0..2 {
            for k in 0..TAPS {
                self.taps[s][k] = ((TAP_MS[s][k] * 0.001 * self.rate) as usize).clamp(1, len - 1);
            }
        }
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = f64::from(rate.max(8000.0));
        self.alloc_reflections();
        self.update_all();
    }

    pub fn reset(&mut self) {
        for s in self.slots.iter_mut() {
            s.st = [[State::default(); SECTIONS]; 2];
            s.det.s = State::default();
            s.det.env = 0.0;
        }
    }

    /// Call after changing `bands`, `auto_gain` or the rate: the filters are designed again.
    pub fn update_all(&mut self) {
        for i in 0..BANDS {
            self.design_slot(i, None);
        }
        self.comp_db = if self.auto_gain { self.auto_gain_db() } else { 0.0 };
    }

    fn design_slot(&mut self, i: usize, gain_db: Option<f64>) {
        let b = self.bands[i];
        let g = gain_db.unwrap_or_else(|| f64::from(b.gain_db));
        let s = &mut self.slots[i];
        s.now_db = g;
        s.chain = if b.on { design(&b, g, self.rate) } else { Chain::OFF };
        let f = f64::from(b.freq).clamp(10.0, self.rate * 0.49);
        let w = 2.0 * PI * f / self.rate;
        let al = w.sin() / (2.0 * f64::from(b.q).clamp(0.3, 10.0));
        s.det.c = Coef::norm(al, 0.0, -al, 1.0 + al, -2.0 * w.cos(), 1.0 - al);
    }

    /// The response of all the bands at `f` Hz, in dB (placement is ignored: every band counts).
    pub fn response_db(&self, f: f32) -> f32 {
        let f = f64::from(f);
        let m: f64 = self.slots.iter().zip(&self.bands).filter(|(_, b)| b.on).map(|(s, _)| s.chain.mag(f, self.rate)).product();
        (20.0 * m.max(1e-9).log10()) as f32
    }

    /// One band's own response at `f` Hz, in dB.
    pub fn band_response_db(&self, i: usize, f: f32) -> f32 {
        if i >= BANDS || !self.bands[i].on {
            return 0.0;
        }
        (20.0 * self.slots[i].chain.mag(f64::from(f), self.rate).max(1e-9).log10()) as f32
    }

    /// The gain that brings the mean response (log-spaced 30 Hz..16 kHz, weighted towards the lows like music) back
    /// to 0 dB, in dB (0 or negative for boosts, positive for cuts).
    pub fn auto_gain_db(&self) -> f64 {
        let (mut sum, mut wsum) = (0.0, 0.0);
        for k in 0..64 {
            let f = 30.0 * (16000.0f64 / 30.0).powf(f64::from(k) / 63.0);
            let w = 1.0 / f.sqrt();
            sum += f64::from(self.response_db(f as f32)) * w;
            wsum += w;
        }
        -sum / wsum
    }

    /// Filters `l` and `r` in place.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        let mut at = 0;
        while at < n {
            let len = BLOCK.min(n - at);
            self.advance_dynamics();
            let target = self.comp_db;
            let (l, r) = (&mut l[at..at + len], &mut r[at..at + len]);
            for i in 0..len {
                let (mut x, mut y) = (f64::from(l[i]), f64::from(r[i]));
                if let Some(s) = self.solo.filter(|&s| s < BANDS && self.bands[s].on) {
                    let c = self.slots[s].det.c;
                    let sl = &mut self.slots[s];
                    x = tick(&c, &mut sl.st[0][0], x);
                    y = tick(&c, &mut sl.st[1][0], y);
                } else {
                    for b in 0..BANDS {
                        if !self.bands[b].on {
                            continue;
                        }
                        let (place, slot) = (self.bands[b].place, &mut self.slots[b]);
                        match place {
                            Place::Stereo => {
                                let (x0, y0) = (x, y);
                                for k in 0..slot.chain.n {
                                    x = tick(&slot.chain.c[k], &mut slot.st[0][k], x);
                                    y = tick(&slot.chain.c[k], &mut slot.st[1][k], y);
                                }
                                let depth = f64::from(self.bands[b].depth.clamp(0.0, 1.0));
                                if depth > 0.0 {
                                    // What the band added (or took away), shared between the centre and the sides.
                                    let (dm, ds) = (((x - x0) + (y - y0)) * 0.5, ((x - x0) - (y - y0)) * 0.5);
                                    let (mut ol, mut or) = (0.0, 0.0);
                                    let dm_kept = if slot.now_db >= 0.0 {
                                        // A boost: part of it goes back into short reflections, different on each side.
                                        let line = &mut self.refl[b];
                                        let len = line.len();
                                        let at = self.rpos[b];
                                        line[at] = dm as f32;
                                        for k in 0..TAPS {
                                            ol += TAP_GAIN[0][k] * f64::from(line[(at + len - self.taps[0][k]) % len]);
                                            or += TAP_GAIN[1][k] * f64::from(line[(at + len - self.taps[1][k]) % len]);
                                        }
                                        self.rpos[b] = (at + 1) % len;
                                        // A soft top, as a distant room has.
                                        let lp = &mut self.rlp[b];
                                        let (l0, r0) = (ol, or);
                                        *lp += (0.5 * (l0 + r0) - *lp) * 0.3;
                                        ol = l0 - (l0 - *lp) * 0.3 * depth;
                                        or = r0 - (r0 - *lp) * 0.3 * depth;
                                        dm * (1.0 - 0.5 * depth)
                                    } else {
                                        // A cut: the centre keeps more of what it had, the sides take the cut.
                                        dm * (1.0 - depth)
                                    };
                                    x = x0 + dm_kept + ds + depth * ol;
                                    y = y0 + dm_kept - ds + depth * or;
                                }
                            }
                            Place::Left => {
                                for k in 0..slot.chain.n {
                                    x = tick(&slot.chain.c[k], &mut slot.st[0][k], x);
                                }
                            }
                            Place::Right => {
                                for k in 0..slot.chain.n {
                                    y = tick(&slot.chain.c[k], &mut slot.st[1][k], y);
                                }
                            }
                            Place::Mid | Place::Side => {
                                let (mut m, mut s) = ((x + y) * 0.5, (x - y) * 0.5);
                                let (v, idx) = if place == Place::Mid { (&mut m, 0) } else { (&mut s, 1) };
                                for k in 0..slot.chain.n {
                                    *v = tick(&slot.chain.c[k], &mut slot.st[idx][k], *v);
                                }
                                x = m + s;
                                y = m - s;
                            }
                        }
                    }
                    // Dynamic bands listen to what reaches them (before this block's own change).
                    for b in 0..BANDS {
                        if self.bands[b].on && self.bands[b].dyn_range_db != 0.0 {
                            let d = &mut self.slots[b].det;
                            let c = d.c;
                            let v = tick(&c, &mut d.s, (f64::from(l[i]) + f64::from(r[i])) * 0.5).abs();
                            let k = if v > d.env { 0.01 } else { 0.0005 };
                            d.env += (v - d.env) * k;
                        }
                    }
                }
                self.comp_now += (target - self.comp_now) * 0.001;
                let g = 10f64.powf(self.comp_now / 20.0);
                l[i] = (x * g) as f32;
                r[i] = (y * g) as f32;
            }
            self.peak = [l.iter().fold(0.0f32, |m, v| m.max(v.abs())), r.iter().fold(0.0f32, |m, v| m.max(v.abs()))];
            at += len;
        }
    }

    /// Moves each dynamic band's gain towards what its level asks and designs its filter again.
    fn advance_dynamics(&mut self) {
        for i in 0..BANDS {
            let b = self.bands[i];
            if !b.on || b.dyn_range_db == 0.0 {
                continue;
            }
            let level_db = 20.0 * self.slots[i].det.env.max(1e-9).log10();
            let amount = ((level_db - f64::from(b.dyn_thresh_db)) / 12.0).clamp(0.0, 1.0);
            let want = f64::from(b.gain_db) + f64::from(b.dyn_range_db) * amount;
            let g = self.slots[i].now_db + (want - self.slots[i].now_db) * 0.3;
            let (keep_det, keep_env) = (self.slots[i].det.s, self.slots[i].det.env);
            self.design_slot(i, Some(g));
            self.slots[i].det.s = keep_det;
            self.slots[i].det.env = keep_env;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;

    fn eq_with(bands: &[(usize, Band)]) -> Eq {
        let mut e = Eq::new(RATE);
        for (i, b) in bands {
            e.bands[*i] = Band { on: true, ..*b };
        }
        e.update_all();
        e
    }

    fn sine(f: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| amp * (std::f32::consts::TAU * f * i as f32 / RATE).sin()).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// The gain, in dB, a sine of `f` Hz gets (after the start has settled).
    fn measured_db(e: &mut Eq, f: f32) -> f32 {
        let x = sine(f, 0.1, 24000);
        let (mut l, mut r) = (x.clone(), x.clone());
        e.reset();
        e.process(&mut l, &mut r);
        20.0 * (rms(&l[12000..]) / rms(&x[12000..])).log10()
    }

    #[test]
    fn a_bell_boosts_where_it_sits_and_nowhere_else() {
        let mut e = eq_with(&[(0, Band { freq: 1000.0, gain_db: 6.0, q: 1.0, ..Band::default() })]);
        assert!((e.response_db(1000.0) - 6.0).abs() < 0.05);
        assert!(e.response_db(50.0).abs() < 0.3 && e.response_db(15000.0).abs() < 0.3);
        assert!((measured_db(&mut e, 1000.0) - 6.0).abs() < 0.1);
    }

    #[test]
    fn cuts_follow_their_slopes() {
        for (slope, idx) in [(6u32, 0u8), (12, 1), (18, 2), (24, 3), (36, 4), (48, 5), (72, 6), (96, 7)] {
            let e = eq_with(&[(0, Band { kind: Kind::LowCut, freq: 1000.0, slope: idx, ..Band::default() })]);
            assert!((e.response_db(1000.0) + 3.0).abs() < 0.3, "{slope}: -3 dB at the corner, got {}", e.response_db(1000.0));
            let octave = e.response_db(500.0);
            assert!((octave + slope as f32).abs() < slope as f32 * 0.2 + 1.0, "{slope} dB/oct: {octave} dB an octave down");
            assert!(e.response_db(8000.0).abs() < 0.5, "{slope}: the pass band stays flat");
            assert!(e.response_db(500.0).is_finite());
        }
    }

    #[test]
    fn a_high_cut_mirrors_a_low_cut() {
        let e = eq_with(&[(0, Band { kind: Kind::HighCut, freq: 2000.0, slope: 3, ..Band::default() })]);
        assert!((e.response_db(2000.0) + 3.0).abs() < 0.3);
        assert!((e.response_db(4000.0) + 24.0).abs() < 2.5, "{}", e.response_db(4000.0));
        assert!(e.response_db(100.0).abs() < 0.1);
    }

    #[test]
    fn shelves_tilt_notch_and_band_pass() {
        let e = eq_with(&[(0, Band { kind: Kind::LowShelf, freq: 200.0, gain_db: 8.0, ..Band::default() })]);
        assert!((e.response_db(20.0) - 8.0).abs() < 0.5 && e.response_db(5000.0).abs() < 0.5);
        let e = eq_with(&[(0, Band { kind: Kind::HighShelf, freq: 4000.0, gain_db: -6.0, ..Band::default() })]);
        assert!((e.response_db(18000.0) + 6.0).abs() < 0.7 && e.response_db(100.0).abs() < 0.2);
        let e = eq_with(&[(0, Band { kind: Kind::Tilt, freq: 1000.0, gain_db: 6.0, ..Band::default() })]);
        assert!(e.response_db(40.0) < -2.0 && e.response_db(16000.0) > 2.0, "{} {}", e.response_db(40.0), e.response_db(16000.0));
        let e = eq_with(&[(0, Band { kind: Kind::Notch, freq: 1000.0, q: 4.0, ..Band::default() })]);
        assert!(e.response_db(1000.0) < -40.0 && e.response_db(200.0).abs() < 0.3);
        let e = eq_with(&[(0, Band { kind: Kind::BandPass, freq: 1000.0, q: 2.0, ..Band::default() })]);
        assert!(e.response_db(1000.0).abs() < 0.2 && e.response_db(100.0) < -15.0 && e.response_db(10000.0) < -15.0);
    }

    fn stereo_level_db(e: &mut Eq, f: f32, side_only: bool) -> f32 {
        let x = sine(f, 0.1, 24000);
        let (mut l, mut r): (Vec<f32>, Vec<f32>) = if side_only { (x.clone(), x.iter().map(|v| -v).collect()) } else { (x.clone(), x.clone()) };
        e.reset();
        e.process(&mut l, &mut r);
        20.0 * (rms(&l[12000..]) / rms(&x[12000..])).log10()
    }

    #[test]
    fn depth_moves_a_cut_from_the_centre_to_the_sides() {
        let band = |depth| Band { freq: 1000.0, gain_db: -12.0, q: 1.0, depth, ..Band::default() };
        let mut flat = eq_with(&[(0, band(0.0))]);
        assert!((stereo_level_db(&mut flat, 1000.0, false) + 12.0).abs() < 0.3, "no depth: the centre is cut");
        let mut half = eq_with(&[(0, band(0.5))]);
        let mid = stereo_level_db(&mut half, 1000.0, false);
        assert!(mid < -3.0 && mid > -9.0, "half depth: the centre is cut less: {mid}");
        let mut full = eq_with(&[(0, band(1.0))]);
        assert!(stereo_level_db(&mut full, 1000.0, false).abs() < 0.3, "full depth: the centre is left alone");
        assert!((stereo_level_db(&mut full, 1000.0, true) + 12.0).abs() < 0.3, "full depth: the sides take the whole cut");
    }

    #[test]
    fn depth_on_a_boost_widens_and_pulls_back() {
        let band = |depth| Band { freq: 1000.0, gain_db: 9.0, q: 1.0, depth, ..Band::default() };
        let mono = sine(1000.0, 0.1, 24000);
        let run = |depth: f32| {
            let mut e = eq_with(&[(0, band(depth))]);
            let (mut l, mut r) = (mono.clone(), mono.clone());
            e.process(&mut l, &mut r);
            (l[12000..].to_vec(), r[12000..].to_vec())
        };
        let (l0, r0) = run(0.0);
        let (l1, r1) = run(1.0);
        let side = |l: &[f32], r: &[f32]| rms(&l.iter().zip(r).map(|(a, b)| (a - b) * 0.5).collect::<Vec<_>>());
        let mid = |l: &[f32], r: &[f32]| rms(&l.iter().zip(r).map(|(a, b)| (a + b) * 0.5).collect::<Vec<_>>());
        assert!(side(&l0, &r0) < 1e-6, "a mono sound stays mono without depth");
        assert!(side(&l1, &r1) > 0.2 * mid(&l1, &r1), "depth makes the boosted part wide: side {} mid {}", side(&l1, &r1), mid(&l1, &r1));
        assert!(mid(&l1, &r1) < mid(&l0, &r0), "and less direct in the centre");
        assert!(l1.iter().chain(&r1).all(|v| v.is_finite()));
    }

    #[test]
    fn depth_only_counts_on_stereo_bands() {
        for place in [Place::Left, Place::Right, Place::Mid, Place::Side] {
            let a = Band { freq: 1000.0, gain_db: 6.0, place, ..Band::default() };
            let x = sine(1000.0, 0.1, 6000);
            let run = |b: Band| {
                let mut e = eq_with(&[(0, b)]);
                let (mut l, mut r) = (x.clone(), x.clone());
                e.process(&mut l, &mut r);
                (l, r)
            };
            assert_eq!(run(a), run(Band { depth: 1.0, ..a }), "{place:?}");
        }
    }

    #[test]
    fn a_band_on_one_side_leaves_the_other_alone() {
        let x = sine(1000.0, 0.1, 24000);
        let mut e = eq_with(&[(0, Band { freq: 1000.0, gain_db: 12.0, place: Place::Left, ..Band::default() })]);
        let (mut l, mut r) = (x.clone(), x.clone());
        e.process(&mut l, &mut r);
        assert!(rms(&l[12000..]) > rms(&x[12000..]) * 3.5);
        assert!((rms(&r[12000..]) / rms(&x[12000..]) - 1.0).abs() < 1e-4);
        // Mid leaves a side-only signal as it is; Side leaves a mid-only signal as it is.
        let mut e = eq_with(&[(0, Band { freq: 1000.0, gain_db: 12.0, place: Place::Mid, ..Band::default() })]);
        let (mut l, mut r): (Vec<f32>, Vec<f32>) = (x.clone(), x.iter().map(|v| -v).collect());
        e.process(&mut l, &mut r);
        assert!((rms(&l[12000..]) / rms(&x[12000..]) - 1.0).abs() < 1e-4);
        let mut e = eq_with(&[(0, Band { freq: 1000.0, gain_db: 12.0, place: Place::Side, ..Band::default() })]);
        let (mut l, mut r) = (x.clone(), x.clone());
        e.process(&mut l, &mut r);
        assert!((rms(&l[12000..]) / rms(&x[12000..]) - 1.0).abs() < 1e-4 && l == r);
    }

    #[test]
    fn a_dynamic_band_moves_with_the_level() {
        let band = Band { freq: 1000.0, gain_db: 0.0, q: 1.0, dyn_range_db: -12.0, dyn_thresh_db: -30.0, ..Band::default() };
        let mut e = eq_with(&[(0, band)]);
        let quiet = sine(1000.0, 0.001, 48000);
        let (mut l, mut r) = (quiet.clone(), quiet.clone());
        e.process(&mut l, &mut r);
        assert!((rms(&l[24000..]) / rms(&quiet[24000..])).log10().abs() * 20.0 < 0.5, "a quiet band stays as it is");
        let mut e = eq_with(&[(0, band)]);
        let loud = sine(1000.0, 0.5, 48000);
        let (mut l, mut r) = (loud.clone(), loud.clone());
        e.process(&mut l, &mut r);
        let db = 20.0 * (rms(&l[36000..]) / rms(&loud[36000..])).log10();
        assert!(db < -8.0 && db > -13.0, "a loud band is pulled down by about its range: {db} dB");
    }

    #[test]
    fn auto_gain_takes_a_boost_back() {
        let mut e = eq_with(&[(0, Band { kind: Kind::LowShelf, freq: 200.0, gain_db: 10.0, ..Band::default() })]);
        e.auto_gain = true;
        e.update_all();
        let g = e.auto_gain_db();
        assert!(g < -2.0 && g > -10.0, "{g}");
        let x: Vec<f32> = (0..96000).map(|i| ((i as f32 * 12.9898).sin() * 43758.547).fract() * 0.2).collect();
        let (mut l, mut r) = (x.clone(), x.clone());
        e.process(&mut l, &mut r);
        e.process(&mut l, &mut r);
        assert!(l.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn solo_plays_only_the_band() {
        let mut e = eq_with(&[(0, Band { freq: 5000.0, gain_db: 0.0, q: 2.0, ..Band::default() })]);
        e.solo = Some(0);
        assert!(measured_db(&mut e, 100.0) < -20.0);
        assert!(measured_db(&mut e, 5000.0) > -1.0);
    }

    #[test]
    fn all_the_bands_together_are_stable() {
        let mut e = Eq::new(RATE);
        for i in 0..BANDS {
            e.bands[i] = Band { on: true, kind: Kind::ALL[i % 8], freq: 30.0 * 1.3f32.powi(i as i32), gain_db: if i % 2 == 0 { 9.0 } else { -9.0 }, q: 0.5 + (i % 5) as f32 * 3.0, slope: (i % 8) as u8, place: Place::ALL[i % 5], dyn_range_db: if i % 3 == 0 { -6.0 } else { 0.0 }, depth: if i % 2 == 0 { 1.0 } else { 0.4 }, ..Band::default() };
        }
        e.update_all();
        let x: Vec<f32> = (0..96000).map(|i| ((i as f32 * 12.9898).sin() * 43758.547).fract() * 0.5).collect();
        let (mut l, mut r) = (x.clone(), x.iter().rev().copied().collect::<Vec<_>>());
        e.process(&mut l, &mut r);
        assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 200.0));
    }

    #[test]
    fn a_slow_cut_at_the_bottom_is_clean_in_f32_material() {
        let mut e = eq_with(&[(0, Band { kind: Kind::LowCut, freq: 20.0, slope: 7, ..Band::default() })]);
        let x = sine(1000.0, 0.5, 48000);
        let (mut l, mut r) = (x.clone(), x.clone());
        e.process(&mut l, &mut r);
        assert!((rms(&l[24000..]) / rms(&x[24000..]) - 1.0).abs() < 0.01);
    }
}
