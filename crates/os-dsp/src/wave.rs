// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! What Eros Wave does to a sound: the classic edits on a range of frames (trim, cut, silence, reverse, invert,
//! normalize, fades, de-click), the spectrogram it shows (log frequency, 20 Hz to 20 kHz, in the Eros Obsidian colours),
//! and the spectral Erase (a rectangle of time and frequency, attenuated with soft edges so nothing clicks).
//! Written for Eros Studio; every function works on whole buffers and none is meant for the audio thread.

use crate::tone::Fft;
use std::f32::consts::PI;

/// Two channels of audio.
#[derive(Debug, Clone, PartialEq)]
pub struct Buf {
    pub rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl Buf {
    pub fn frames(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    /// `a..b` held inside the sound (`a <= b`).
    pub fn range(&self, a: usize, b: usize) -> (usize, usize) {
        let n = self.frames();
        (a.min(n), b.min(n).max(a.min(n)))
    }

    /// Only frames `a..b` stay.
    pub fn trim(&mut self, a: usize, b: usize) {
        let (a, b) = self.range(a, b);
        self.left = self.left[a..b].to_vec();
        self.right = self.right[a..b].to_vec();
    }

    /// Frames `a..b` go; what follows moves up.
    pub fn cut(&mut self, a: usize, b: usize) {
        let (a, b) = self.range(a, b);
        self.left.drain(a..b);
        self.right.drain(a..b);
    }

    fn each(&mut self, a: usize, b: usize, mut f: impl FnMut(usize, &mut f32, &mut f32)) {
        let (a, b) = self.range(a, b);
        for i in a..b {
            let (l, r) = (&mut self.left[i], &mut self.right[i]);
            f(i - a, l, r);
        }
    }

    pub fn silence(&mut self, a: usize, b: usize) {
        self.each(a, b, |_, l, r| (*l, *r) = (0.0, 0.0));
    }

    pub fn invert(&mut self, a: usize, b: usize) {
        self.each(a, b, |_, l, r| (*l, *r) = (-*l, -*r));
    }

    pub fn reverse(&mut self, a: usize, b: usize) {
        let (a, b) = self.range(a, b);
        self.left[a..b].reverse();
        self.right[a..b].reverse();
    }

    /// Peak of frames `a..b`.
    pub fn peak(&self, a: usize, b: usize) -> f32 {
        let (a, b) = self.range(a, b);
        (a..b).fold(0.0, |m, i| m.max(self.left[i].abs()).max(self.right[i].abs()))
    }

    /// Frames `a..b` scaled so their peak is `db` dBFS (0 for the full scale). `false` when they are silent.
    pub fn normalize(&mut self, a: usize, b: usize, db: f32) -> bool {
        let p = self.peak(a, b);
        if p < 1.0e-9 {
            return false;
        }
        let g = 10f32.powf(db / 20.0) / p;
        self.each(a, b, |_, l, r| (*l, *r) = (*l * g, *r * g));
        true
    }

    /// A fade from silence to full over frames `a..b`; `curve` -1..1 bends it (0 straight, above 0 slow to start, below 0
    /// quick to start).
    pub fn fade_in(&mut self, a: usize, b: usize, curve: f32) {
        let n = self.range(a, b);
        let len = (n.1 - n.0).max(1) as f32;
        self.each(a, b, |i, l, r| {
            let g = shape((i as f32 + 0.5) / len, curve);
            (*l, *r) = (*l * g, *r * g);
        });
    }

    /// A fade from full to silence over frames `a..b`.
    pub fn fade_out(&mut self, a: usize, b: usize, curve: f32) {
        let n = self.range(a, b);
        let len = (n.1 - n.0).max(1) as f32;
        self.each(a, b, |i, l, r| {
            let g = shape(1.0 - (i as f32 + 0.5) / len, curve);
            (*l, *r) = (*l * g, *r * g);
        });
    }

    /// De-click on frames `a..b`: a sample that jumps away from both neighbours (more than `8` times the usual step of
    /// its surroundings and over 0.05) is replaced by the line between them. Returns how many were mended.
    pub fn declick(&mut self, a: usize, b: usize) -> usize {
        let (a, b) = self.range(a, b);
        let mut mended = 0;
        for ch in [&mut self.left, &mut self.right] {
            if b < a + 3 {
                continue;
            }
            // The usual step: the mean absolute difference of the range, with the spikes counting for little.
            let mut steps: Vec<f32> = (a + 1..b).map(|i| (ch[i] - ch[i - 1]).abs()).collect();
            steps.sort_by(|x, y| x.total_cmp(y));
            let usual = steps[steps.len() / 2].max(1.0e-4);
            for i in a + 1..b - 1 {
                let (p, x, n) = (ch[i - 1], ch[i], ch[i + 1]);
                let (d1, d2) = (x - p, x - n);
                if d1.abs() > 8.0 * usual && d2.abs() > 8.0 * usual && d1.abs() > 0.05 && d1.signum() == d2.signum() {
                    ch[i] = (p + n) / 2.0;
                    mended += 1;
                }
            }
        }
        mended
    }
}

fn shape(x: f32, curve: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x.powf(2f32.powf(curve.clamp(-1.0, 1.0) * 2.0))
}

const SPEC_N: usize = 4096;
/// The spectrogram's lowest and highest frequencies.
pub const F_LOW: f32 = 20.0;
pub const F_HIGH: f32 = 20_000.0;

/// Row `r` of `rows` (0 at the top) as a frequency: log from `F_HIGH` down to `F_LOW`.
pub fn row_hz(r: usize, rows: usize) -> f32 {
    let x = 1.0 - (r as f32 + 0.5) / rows.max(1) as f32;
    F_LOW * (F_HIGH / F_LOW).powf(x)
}

/// The row (0 at the top) of frequency `hz`, as a fraction of `rows`.
pub fn hz_row(hz: f32, rows: usize) -> f32 {
    let x = (hz.clamp(F_LOW, F_HIGH) / F_LOW).ln() / (F_HIGH / F_LOW).ln();
    (1.0 - x) * rows as f32
}

/// Magnitudes in 0..=255 (-100 dB to 0 dB of a full-scale sine), `cols` columns over frames `a..b` of the mix of both
/// channels, `rows` rows from `F_HIGH` (row 0) down to `F_LOW`. Row-major.
pub struct Spectrogram {
    pub cols: usize,
    pub rows: usize,
    pub data: Vec<u8>,
}

pub fn spectrogram(b: &Buf, a: usize, z: usize, cols: usize, rows: usize) -> Spectrogram {
    let (a, z) = b.range(a, z);
    let mut data = vec![0u8; cols * rows];
    if cols == 0 || rows == 0 || z <= a {
        return Spectrogram { cols, rows, data };
    }
    let fft = Fft::new(SPEC_N);
    let win: Vec<f32> = (0..SPEC_N).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / SPEC_N as f32).cos()).collect();
    let hz_per_bin = b.rate as f32 / SPEC_N as f32;
    let (mut re, mut im) = (vec![0.0f32; SPEC_N], vec![0.0f32; SPEC_N]);
    let mut mag = vec![0.0f32; SPEC_N / 2];
    for c in 0..cols {
        let centre = a + ((z - a) as f64 * (c as f64 + 0.5) / cols as f64) as usize;
        let start = centre as isize - (SPEC_N / 2) as isize;
        for i in 0..SPEC_N {
            let k = start + i as isize;
            let x = if k >= 0 && (k as usize) < b.frames() { 0.5 * (b.left[k as usize] + b.right[k as usize]) } else { 0.0 };
            re[i] = x * win[i];
            im[i] = 0.0;
        }
        fft.run(&mut re, &mut im);
        for k in 0..SPEC_N / 2 {
            // A full-scale sine gives SPEC_N / 4 with this window.
            mag[k] = (re[k] * re[k] + im[k] * im[k]).sqrt() / (SPEC_N as f32 / 4.0);
        }
        for r in 0..rows {
            let (lo, hi) = (row_hz(r + 1, rows).min(row_hz(r, rows)), row_hz(r, rows));
            let (k0, k1) = ((lo / hz_per_bin) as usize, (hi / hz_per_bin).ceil() as usize);
            let top = (k0..=k1.max(k0)).filter(|&k| k < mag.len()).map(|k| mag[k]).fold(0.0f32, f32::max);
            let db = 20.0 * top.max(1.0e-6).log10();
            data[r * cols + c] = ((db + 100.0) / 100.0 * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    Spectrogram { cols, rows, data }
}

/// The Eros Obsidian colour of energy `v`: deep black-blue, violet, magenta, neon crimson, white at the peaks (0xRRGGBB).
pub fn obsidian(v: u8) -> u32 {
    const STOPS: [(f32, [f32; 3]); 5] =
        [(0.0, [14.0, 16.0, 21.0]), (0.35, [124.0, 77.0, 255.0]), (0.6, [217.0, 38.0, 130.0]), (0.85, [255.0, 46.0, 76.0]), (1.0, [255.0, 255.0, 255.0])];
    let x = f32::from(v) / 255.0;
    // Quiet things stay dark: the gradient starts above -70 dB.
    let x = ((x - 0.15) / 0.85).clamp(0.0, 1.0);
    let i = STOPS.iter().position(|s| s.0 >= x).unwrap_or(4).max(1);
    let (a, b) = (STOPS[i - 1], STOPS[i]);
    let t = (x - a.0) / (b.0 - a.0);
    let c = |k: usize| (a.1[k] + (b.1[k] - a.1[k]) * t).round() as u32;
    c(0) << 16 | c(1) << 8 | c(2)
}

const ERASE_N: usize = 2048;
const ERASE_HOP: usize = ERASE_N / 4;

/// Spectral Erase: the rectangle of frames `a..z` and `hz0..hz1` is attenuated by `amount` (0..=1; 1 removes it), with
/// edges `feather` (0..=1 of the rectangle's own size, at most half) wide in time and frequency. Done with an overlapped
/// short-time transform; what lies outside the rectangle and its edges comes back as it was.
pub fn erase(b: &mut Buf, a: usize, z: usize, hz0: f32, hz1: f32, amount: f32, feather: f32) {
    let (a, z) = b.range(a, z);
    let (hz0, hz1) = (hz0.min(hz1).max(0.0), hz0.max(hz1));
    if z <= a || hz1 <= hz0 {
        return;
    }
    let fft = Fft::new(ERASE_N);
    let win: Vec<f32> = (0..ERASE_N).map(|i| (PI * (i as f32 + 0.5) / ERASE_N as f32).sin()).collect();
    let n = b.frames();
    let fe = feather.clamp(0.0, 0.5);
    let (ft, ff) = (((z - a) as f32 * fe).max(1.0), (hz1 - hz0) * fe);
    let rate = b.rate as f32;
    // The gain of the cell at frame `t` and frequency `hz`: 1 outside, `1 - amount` inside, a raised cosine between.
    let gain = |t: f32, hz: f32| -> f32 {
        let edge = |x: f32, lo: f32, hi: f32, w: f32| -> f32 {
            if w <= 0.0 {
                return if x >= lo && x <= hi { 1.0 } else { 0.0 };
            }
            let up = ((x - (lo - w)) / w).clamp(0.0, 1.0);
            let down = (((hi + w) - x) / w).clamp(0.0, 1.0);
            let s = |v: f32| 0.5 - 0.5 * (PI * v).cos();
            s(up).min(s(down))
        };
        let inside = edge(t, a as f32, z as f32, ft) * edge(hz, hz0, hz1, ff);
        1.0 - amount.clamp(0.0, 1.0) * inside
    };
    let first = (a as isize - ft as isize - ERASE_N as isize).max(0) as usize / ERASE_HOP * ERASE_HOP;
    let last = (z + ft as usize + ERASE_N).min(n + ERASE_N);
    for ch in 0..2 {
        let src = if ch == 0 { b.left.clone() } else { b.right.clone() };
        let (mut acc, mut wsum) = (vec![0.0f32; n], vec![0.0f32; n]);
        let (mut re, mut im) = (vec![0.0f32; ERASE_N], vec![0.0f32; ERASE_N]);
        let mut s = first;
        while s < last {
            for i in 0..ERASE_N {
                re[i] = src.get(s + i).copied().unwrap_or(0.0) * win[i];
                im[i] = 0.0;
            }
            fft.run(&mut re, &mut im);
            let centre = (s + ERASE_N / 2) as f32;
            for k in 0..=ERASE_N / 2 {
                let g = gain(centre, k as f32 * rate / ERASE_N as f32);
                re[k] *= g;
                im[k] *= g;
                if k > 0 && k < ERASE_N / 2 {
                    re[ERASE_N - k] = re[k];
                    im[ERASE_N - k] = -im[k];
                }
            }
            // Inverse by conjugation.
            for v in im.iter_mut() {
                *v = -*v;
            }
            fft.run(&mut re, &mut im);
            for i in 0..ERASE_N {
                if s + i < n {
                    acc[s + i] += re[i] / ERASE_N as f32 * win[i];
                    wsum[s + i] += win[i] * win[i];
                }
            }
            s += ERASE_HOP;
        }
        let out = if ch == 0 { &mut b.left } else { &mut b.right };
        for i in 0..n {
            // Where the frames cover the sample fully they rebuild it; elsewhere it stays as it was.
            if wsum[i] > 1.0e-3 && i >= first && i < last.saturating_sub(ERASE_N) {
                out[i] = acc[i] / wsum[i];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: u32, secs: f32, amp: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize).map(|i| (2.0 * PI * hz * i as f32 / rate as f32).sin() * amp).collect()
    }

    fn buf(hz: f32) -> Buf {
        let t = tone(hz, 44100, 1.0, 0.5);
        Buf { rate: 44100, left: t.clone(), right: t }
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn the_classic_edits() {
        let mut b = Buf { rate: 44100, left: (0..10).map(|i| i as f32 / 10.0).collect(), right: vec![0.5; 10] };
        b.cut(2, 5);
        assert_eq!(b.left.len(), 7);
        assert_eq!(b.left[2], 0.5);
        b.trim(1, 4);
        assert_eq!(b.left, [0.1, 0.5, 0.6]);
        b.reverse(0, 3);
        assert_eq!(b.left, [0.6, 0.5, 0.1]);
        b.invert(0, 1);
        assert_eq!(b.left[0], -0.6);
        b.silence(1, 3);
        assert_eq!((b.left[1], b.right[2]), (0.0, 0.0));
        // Ranges past the end are held inside.
        b.cut(2, 99);
        assert_eq!(b.frames(), 2);
    }

    #[test]
    fn normalize_and_fades() {
        let mut b = buf(440.0);
        assert!(b.normalize(0, 44100, 0.0));
        assert!((b.peak(0, 44100) - 1.0).abs() < 1e-5);
        assert!(b.normalize(0, 44100, -6.0));
        assert!((b.peak(0, 44100) - 0.501).abs() < 0.002);
        let mut q = Buf { rate: 44100, left: vec![0.0; 100], right: vec![0.0; 100] };
        assert!(!q.normalize(0, 100, 0.0), "silence is left alone");
        let mut f = Buf { rate: 44100, left: vec![1.0; 1000], right: vec![1.0; 1000] };
        f.fade_in(0, 500, 0.0);
        f.fade_out(500, 1000, 0.0);
        assert!(f.left[0] < 0.01 && f.left[999] < 0.01 && (f.left[499] - 1.0).abs() < 0.01);
        assert!(f.left[250] > 0.45 && f.left[250] < 0.55);
        // A bent fade starts slower than a straight one.
        let mut g = Buf { rate: 44100, left: vec![1.0; 1000], right: vec![1.0; 1000] };
        g.fade_in(0, 1000, 1.0);
        assert!(g.left[250] < f.left[250]);
    }

    #[test]
    fn clicks_are_mended_and_music_is_not() {
        let mut b = buf(220.0);
        let was = b.left.clone();
        assert_eq!(b.declick(0, 44100), 0, "a clean tone has no clicks");
        assert_eq!(b.left, was);
        b.left[1000] += 0.8;
        b.right[2000] -= 0.7;
        assert_eq!(b.declick(0, 44100), 2);
        assert!((b.left[1000] - was[1000]).abs() < 0.01 && (b.right[2000] - was[2000]).abs() < 0.01);
    }

    #[test]
    fn the_spectrogram_puts_a_tone_on_its_row() {
        let b = buf(1000.0);
        let (cols, rows) = (8, 200);
        let s = spectrogram(&b, 0, b.frames(), cols, rows);
        let hot = (0..rows).max_by_key(|&r| s.data[r * cols + 4]).unwrap();
        let want = hz_row(1000.0, rows);
        assert!((hot as f32 - want).abs() < 3.0, "row {hot}, wanted {want}");
        // 0.5 amplitude is -6 dB: 94 of 100 dB.
        let top = s.data[hot * cols + 4];
        assert!(top > 230, "{top}");
        // Far from the tone it is quiet.
        assert!(s.data[5 * cols + 4] < 60);
        assert_eq!(obsidian(0), 0x0e1015);
        assert_eq!(obsidian(255), 0xffffff);
    }

    #[test]
    fn erase_removes_one_tone_of_two_and_leaves_the_rest_alone() {
        let (low, high) = (tone(500.0, 44100, 1.0, 0.3), tone(5000.0, 44100, 1.0, 0.3));
        let mix: Vec<f32> = low.iter().zip(&high).map(|(a, b)| a + b).collect();
        let mut b = Buf { rate: 44100, left: mix.clone(), right: mix.clone() };
        // The high tone between 0.3 s and 0.7 s.
        erase(&mut b, 13230, 30870, 3000.0, 8000.0, 1.0, 0.2);
        let part = |x: &[f32], a: usize, z: usize| x[a..z].to_vec();
        // Inside: only the low tone stays.
        let inside = part(&b.left, 18000, 26000);
        assert!((rms(&inside) - rms(&low[18000..26000])).abs() < 0.02, "{} {}", rms(&inside), rms(&low[18000..26000]));
        // Before the rectangle and its edges: as it was.
        let before = part(&b.left, 1000, 8000);
        let was = part(&mix, 1000, 8000);
        let err = before.iter().zip(&was).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(err < 1e-3, "{err}");
        let after = part(&b.left, 36000, 43000);
        let was = part(&mix, 36000, 43000);
        assert!(after.iter().zip(&was).all(|(a, b)| (a - b).abs() < 1e-3));
        // Nothing is made louder anywhere.
        assert!(b.peak(0, b.frames()) <= 0.61);
    }
}
