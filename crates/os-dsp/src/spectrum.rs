// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! A stereo spectrum analyser for the editors: one complex FFT of `left + j * right` gives both channels' spectra
//! (the two are told apart by the symmetry of the result), from which each band of a log-spaced frequency axis gets
//! its level (the strongest bin in it, in dBFS for a full-scale sine of 0 dB) and its stereo width (how much of its
//! energy is in the side signal: 0 = all mid, 1 = all side). Written for Eros Studio; the FFT is a plain radix-2.

use std::f32::consts::TAU;

pub const FFT_N: usize = 4096;
/// Bands on the log frequency axis.
pub const BANDS: usize = 192;
pub const F_MIN: f32 = 20.0;
pub const F_MAX: f32 = 20000.0;
pub const FLOOR_DB: f32 = -120.0;

/// The frequency of the lower edge of band `i` (`BANDS` gives the top edge).
pub fn band_edge(i: usize) -> f32 {
    F_MIN * (F_MAX / F_MIN).powf(i as f32 / BANDS as f32)
}

/// The band (as a fraction, 0..BANDS) a frequency falls in.
pub fn band_of(f: f32) -> f32 {
    ((f.max(F_MIN) / F_MIN).ln() / (F_MAX / F_MIN).ln() * BANDS as f32).clamp(0.0, BANDS as f32)
}

pub struct Analyzer {
    rate: f32,
    window: Vec<f32>,
    cos: Vec<f32>,
    sin: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
    /// The bins each band covers: first bin and the end (exclusive), at least one bin wide.
    bins: Vec<(usize, usize)>,
    pub level_db: [f32; BANDS],
    pub width: [f32; BANDS],
}

impl Analyzer {
    pub fn new(rate: f32) -> Analyzer {
        let n = FFT_N;
        let window: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()).collect();
        let cos: Vec<f32> = (0..n / 2).map(|k| (TAU * k as f32 / n as f32).cos()).collect();
        let sin: Vec<f32> = (0..n / 2).map(|k| -(TAU * k as f32 / n as f32).sin()).collect();
        let mut a = Analyzer { rate: rate.max(8000.0), window, cos, sin, re: vec![0.0; n], im: vec![0.0; n], bins: Vec::new(), level_db: [FLOOR_DB; BANDS], width: [0.0; BANDS] };
        a.set_rate(rate);
        a
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.max(8000.0);
        let hz = self.rate / FFT_N as f32;
        self.bins = (0..BANDS)
            .map(|i| {
                let (lo, hi) = (band_edge(i) / hz, band_edge(i + 1) / hz);
                let first = (lo.ceil() as usize).clamp(1, FFT_N / 2 - 1);
                let end = (hi.ceil() as usize).clamp(first + 1, FFT_N / 2);
                (first, end)
            })
            .collect();
    }

    fn fft(&mut self) {
        let n = FFT_N;
        let bits = n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if j > i {
                self.re.swap(i, j);
                self.im.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let (half, step) = (len / 2, n / len);
            for start in (0..n).step_by(len) {
                for k in 0..half {
                    let (wr, wi) = (self.cos[k * step], self.sin[k * step]);
                    let (a, b) = (start + k, start + k + half);
                    let (tr, ti) = (self.re[b] * wr - self.im[b] * wi, self.re[b] * wi + self.im[b] * wr);
                    self.re[b] = self.re[a] - tr;
                    self.im[b] = self.im[a] - ti;
                    self.re[a] += tr;
                    self.im[a] += ti;
                }
            }
            len *= 2;
        }
    }

    /// Analyses the last `FFT_N` samples of `left` and `right` (shorter ones count as silence before them).
    pub fn analyze(&mut self, left: &[f32], right: &[f32]) {
        let n = FFT_N;
        let take = left.len().min(right.len()).min(n);
        let (l, r) = (&left[left.len() - take..], &right[right.len() - take..]);
        for i in 0..n {
            let (a, b) = if i + take >= n { (l[i + take - n], r[i + take - n]) } else { (0.0, 0.0) };
            self.re[i] = a * self.window[i];
            self.im[i] = b * self.window[i];
        }
        self.fft();
        // A full-scale sine is a peak of sum(window) / 2 in a one-sided spectrum.
        let norm = 2.0 / self.window.iter().sum::<f32>();
        for (band, &(first, end)) in self.bins.iter().enumerate() {
            let (mut best, mut side_at_best, mut mid_at_best) = (0.0f32, 0.0f32, 0.0f32);
            for k in first..end {
                let (xr, xi) = (self.re[k], self.im[k]);
                let (yr, yi) = (self.re[n - k], self.im[n - k]);
                // L = (X_k + conj(X_-k)) / 2, R = (X_k - conj(X_-k)) / 2j.
                let (lr, li) = ((xr + yr) * 0.5, (xi - yi) * 0.5);
                let (rr, ri) = ((xi + yi) * 0.5, -(xr - yr) * 0.5);
                let (mr, mi, sr, si) = ((lr + rr) * 0.5, (li + ri) * 0.5, (lr - rr) * 0.5, (li - ri) * 0.5);
                let (pm, ps) = (mr * mr + mi * mi, sr * sr + si * si);
                let total = pm + ps;
                if total > best {
                    best = total;
                    mid_at_best = pm;
                    side_at_best = ps;
                }
            }
            // (|L|² + |R|²) / 2 = |M|² + |S|²: the channels' mean energy, as an amplitude.
            let amp = best.sqrt() * norm;
            self.level_db[band] = if amp > 1e-6 { 20.0 * amp.log10() } else { FLOOR_DB };
            let (pm, ps) = (mid_at_best, side_at_best);
            self.width[band] = if pm + ps > 1e-20 { (ps / (pm + ps)).sqrt() } else { 0.0 };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;

    fn sine(f: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| amp * (TAU * f * i as f32 / RATE).sin()).collect()
    }

    fn peak(a: &Analyzer) -> (usize, f32) {
        a.level_db.iter().copied().enumerate().fold((0, FLOOR_DB), |m, (i, v)| if v > m.1 { (i, v) } else { m })
    }

    #[test]
    fn a_sine_shows_at_its_frequency_and_level() {
        let mut a = Analyzer::new(RATE);
        for (f, amp) in [(100.0, 0.5), (1000.0, 0.5), (8000.0, 0.25)] {
            let x = sine(f, amp, 8192);
            a.analyze(&x, &x);
            let (band, db) = peak(&a);
            let at = band_of(f);
            assert!((band as f32 + 0.5 - at).abs() < 2.5, "{f} Hz: band {band}, expected near {at}");
            let want = 20.0 * amp.log10();
            assert!((db - want).abs() < 1.6, "{f} Hz: {db} dB, expected {want} dB");
        }
    }

    #[test]
    fn width_tells_mid_from_side() {
        let mut a = Analyzer::new(RATE);
        let x = sine(1000.0, 0.5, 8192);
        let neg: Vec<f32> = x.iter().map(|v| -v).collect();
        a.analyze(&x, &x);
        let (band, _) = peak(&a);
        assert!(a.width[band] < 0.05, "mono: {}", a.width[band]);
        a.analyze(&x, &neg);
        let (band, _) = peak(&a);
        assert!(a.width[band] > 0.95, "side only: {}", a.width[band]);
        // Only on the left: as much mid as side.
        let zero = vec![0.0; 8192];
        a.analyze(&x, &zero);
        let (band, _) = peak(&a);
        assert!((a.width[band] - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.05, "left only: {}", a.width[band]);
    }

    #[test]
    fn silence_and_short_blocks_are_safe() {
        let mut a = Analyzer::new(44100.0);
        a.analyze(&[0.0; 100], &[0.0; 100]);
        assert!(a.level_db.iter().all(|&v| v == FLOOR_DB));
        a.analyze(&[], &[]);
        a.analyze(&sine(440.0, 0.5, 300), &sine(440.0, 0.5, 300));
        assert!(a.level_db.iter().chain(&a.width).all(|v| v.is_finite()));
    }

    #[test]
    fn the_axis_is_log_and_covers_the_range() {
        assert!((band_edge(0) - F_MIN).abs() < 1e-3 && (band_edge(BANDS) - F_MAX).abs() < 1.0);
        assert!((band_of(1000.0) - BANDS as f32 * (50.0f32).ln() / 1000.0f32.ln()).abs() < 1e-3);
        assert!(band_of(5.0) == 0.0 && band_of(90000.0) == BANDS as f32);
    }
}
