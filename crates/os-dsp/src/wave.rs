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

// ---------------------------------------------------------------------------------------------------------------
// Denoise, stretch and pitch

const DEN_N: usize = 2048;
const DEN_HOP: usize = DEN_N / 4;

/// What background noise looks like: the average strength of every frequency of a stretch that holds only noise.
#[derive(Debug, Clone, PartialEq)]
pub struct NoiseProfile {
    /// Strength of bins `0..=1024` (of a 2048-point transform).
    pub mag: Vec<f32>,
}

fn sine_window() -> Vec<f32> {
    (0..DEN_N).map(|i| (PI * (i as f32 + 0.5) / DEN_N as f32).sin()).collect()
}

/// The noise profile of frames `a..z` (both channels together). `None` when the stretch is shorter than one
/// transform (2048 frames, about 46 ms): there is too little of it to know the noise.
pub fn noise_profile(b: &Buf, a: usize, z: usize) -> Option<NoiseProfile> {
    let (a, z) = b.range(a, z);
    if z - a < DEN_N {
        return None;
    }
    let fft = Fft::new(DEN_N);
    let win = sine_window();
    let mut power = vec![0.0f64; DEN_N / 2 + 1];
    let mut frames = 0usize;
    let (mut re, mut im) = (vec![0.0f32; DEN_N], vec![0.0f32; DEN_N]);
    for ch in [&b.left, &b.right] {
        let mut s = a;
        while s + DEN_N <= z {
            for i in 0..DEN_N {
                re[i] = ch[s + i] * win[i];
                im[i] = 0.0;
            }
            fft.run(&mut re, &mut im);
            for k in 0..=DEN_N / 2 {
                power[k] += f64::from(re[k] * re[k] + im[k] * im[k]);
            }
            frames += 1;
            s += DEN_HOP;
        }
    }
    Some(NoiseProfile { mag: power.iter().map(|p| (p / frames as f64).sqrt() as f32).collect() })
}

/// Removes the noise `p` describes from frames `a..z`: spectral subtraction with a floor of `reduce_db` (how far the
/// noise may fall; 6-30 is usual), gains smoothed over frequency and time so no "musical" residue chirps. Frames
/// outside the range are untouched. `cancel` is looked at between blocks; true when it finished, false when it was
/// cancelled (the buffer is then unchanged).
pub fn denoise(b: &mut Buf, a: usize, z: usize, p: &NoiseProfile, reduce_db: f32, cancel: &std::sync::atomic::AtomicBool) -> bool {
    use std::sync::atomic::Ordering;
    let (a, z) = b.range(a, z);
    if z <= a || p.mag.len() != DEN_N / 2 + 1 {
        return true;
    }
    let n = b.frames();
    let fft = Fft::new(DEN_N);
    let win = sine_window();
    let floor = 10f32.powf(-reduce_db.clamp(0.0, 60.0) / 20.0);
    // Over-subtract a little: the profile is an average, the noise in any frame is above or below it.
    const ALPHA: f32 = 1.6;
    let first = a.saturating_sub(DEN_N) / DEN_HOP * DEN_HOP;
    let last = (z + DEN_N).min(n + DEN_N);
    let mut out: [Vec<f32>; 2] = [b.left.clone(), b.right.clone()];
    for (ch, dst) in out.iter_mut().enumerate() {
        let src = if ch == 0 { &b.left } else { &b.right };
        let (mut acc, mut wsum) = (vec![0.0f32; n], vec![0.0f32; n]);
        let (mut re, mut im) = (vec![0.0f32; DEN_N], vec![0.0f32; DEN_N]);
        let mut prev = vec![1.0f32; DEN_N / 2 + 1];
        let mut gain = vec![1.0f32; DEN_N / 2 + 1];
        let mut s = first;
        let mut blocks = 0usize;
        while s < last {
            blocks += 1;
            if blocks % 16 == 1 && cancel.load(Ordering::Relaxed) {
                return false;
            }
            for i in 0..DEN_N {
                re[i] = src.get(s + i).copied().unwrap_or(0.0) * win[i];
                im[i] = 0.0;
            }
            fft.run(&mut re, &mut im);
            for k in 0..=DEN_N / 2 {
                let m2 = re[k] * re[k] + im[k] * im[k];
                let n2 = p.mag[k] * p.mag[k] * ALPHA * ALPHA;
                gain[k] = if m2 > 1.0e-20 { ((m2 - n2) / m2).max(0.0).sqrt().max(floor) } else { floor };
            }
            // Smooth across three bins, then follow the last frame's gain down slowly.
            let mut sm = gain.clone();
            for k in 1..DEN_N / 2 {
                sm[k] = 0.25 * gain[k - 1] + 0.5 * gain[k] + 0.25 * gain[k + 1];
            }
            for k in 0..=DEN_N / 2 {
                let g = sm[k].max(prev[k] * 0.7);
                prev[k] = g;
                re[k] *= g;
                im[k] *= g;
                if k > 0 && k < DEN_N / 2 {
                    re[DEN_N - k] = re[k];
                    im[DEN_N - k] = -im[k];
                }
            }
            for v in im.iter_mut() {
                *v = -*v;
            }
            fft.run(&mut re, &mut im);
            for i in 0..DEN_N {
                if s + i < n {
                    acc[s + i] += re[i] / DEN_N as f32 * win[i];
                    wsum[s + i] += win[i] * win[i];
                }
            }
            s += DEN_HOP;
        }
        for i in a..z {
            if wsum[i] > 1.0e-3 {
                dst[i] = acc[i] / wsum[i];
            }
        }
    }
    let [l, r] = out;
    b.left = l;
    b.right = r;
    true
}

/// Frames `a..z` become `ratio` times as long (2 doubles it) and are shifted by `semitones`, keeping the other as it is:
/// stretch without changing pitch, pitch without changing length, or both. With `formants` the vowel / timbre colour stays
/// where it was while the pitch moves (a voice shifted up does not become a chipmunk). The rest of the sound stays and
/// moves to follow. Returns the new range of the stretch's frames.
pub fn stretch_pitch(b: &mut Buf, a: usize, z: usize, ratio: f32, semitones: f32, formants: bool) -> (usize, usize) {
    let (a, z) = b.range(a, z);
    if z <= a {
        return (a, z);
    }
    let frames = (((z - a) as f64 * f64::from(ratio.clamp(0.1, 10.0))).round() as usize).max(1);
    let (l, r) = crate::stretch::whole_formant(&b.left[a..z], &b.right[a..z], b.rate, frames, 2f64.powf(f64::from(semitones) / 12.0), formants.then_some(1.0));
    b.left.splice(a..z, l);
    b.right.splice(a..z, r);
    (a, a + frames)
}

/// The frames of the beats of a recording that starts `offset` frames after the first beat... of a tempo: every beat
/// (`bar_of` = 4: every fourth is a bar line) from frame `first`, as (frame, is_bar).
pub fn beat_markers(rate: u32, bpm: f32, first: usize, frames: usize, beats_per_bar: u32) -> Vec<(usize, bool)> {
    if bpm <= 0.0 {
        return Vec::new();
    }
    let beat = f64::from(rate) * 60.0 / f64::from(bpm);
    let mut v = Vec::new();
    let mut i = 0u32;
    loop {
        let at = first as f64 + beat * f64::from(i);
        if at >= frames as f64 {
            break;
        }
        v.push((at.round() as usize, beats_per_bar > 0 && i.is_multiple_of(beats_per_bar)));
        i += 1;
    }
    v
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

    fn noise(n: usize, amp: f32, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                ((s >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    /// Strength of `hz` in `x` (a single-bin DFT).
    fn at_hz(x: &[f32], hz: f32, rate: u32) -> f32 {
        let (mut c, mut s) = (0.0f32, 0.0f32);
        for (i, v) in x.iter().enumerate() {
            let w = 2.0 * PI * hz * i as f32 / rate as f32;
            c += v * w.cos();
            s += v * w.sin();
        }
        2.0 * (c * c + s * s).sqrt() / x.len() as f32
    }

    #[test]
    fn denoise_removes_the_noise_it_was_shown_and_keeps_the_tone() {
        let rate = 44100;
        let (quiet, loud) = (rate as usize / 2, rate as usize);
        let hiss = noise(quiet + loud, 0.05, 7);
        let mut x = hiss.clone();
        for (i, v) in x.iter_mut().enumerate().skip(quiet) {
            *v += 0.4 * (2.0 * PI * 440.0 * i as f32 / rate as f32).sin();
        }
        let mut b = Buf { rate, left: x.clone(), right: x };
        let p = noise_profile(&b, 0, quiet).expect("long enough");
        assert!(noise_profile(&b, 0, 1000).is_none());
        let before = rms(&b.left[..quiet]);
        let tone_before = at_hz(&b.left[quiet + 4000..quiet + 20000], 440.0, rate);
        assert!(denoise(&mut b, 0, quiet + loud, &p, 24.0, &std::sync::atomic::AtomicBool::new(false)));
        let after = rms(&b.left[2048..quiet - 2048]);
        assert!(after < before * 0.25, "noise fell only from {before} to {after}");
        let tone_after = at_hz(&b.left[quiet + 4000..quiet + 20000], 440.0, rate);
        assert!(tone_after > tone_before * 0.85, "the tone went from {tone_before} to {tone_after}");
        assert_eq!(b.frames(), quiet + loud);
    }

    #[test]
    fn denoise_leaves_what_is_outside_the_range_alone_and_can_be_cancelled() {
        let hiss = noise(30000, 0.05, 3);
        let b0 = Buf { rate: 44100, left: hiss.clone(), right: hiss };
        let p = noise_profile(&b0, 0, 8192).unwrap();
        let mut b = b0.clone();
        denoise(&mut b, 10000, 20000, &p, 20.0, &std::sync::atomic::AtomicBool::new(false));
        assert_eq!(b.left[..9000], b0.left[..9000]);
        assert_eq!(b.left[22000..], b0.left[22000..]);
        assert_ne!(b.left[12000..18000], b0.left[12000..18000]);
        let mut c = b0.clone();
        assert!(!denoise(&mut c, 0, 30000, &p, 20.0, &std::sync::atomic::AtomicBool::new(true)));
        assert_eq!(c, b0, "a cancelled denoise changes nothing");
    }

    #[test]
    fn stretch_changes_the_length_and_pitch_the_pitch() {
        let rate = 44100;
        let sine: Vec<f32> = (0..rate as usize).map(|i| (2.0 * PI * 440.0 * i as f32 / rate as f32).sin() * 0.5).collect();
        let mk = || Buf { rate, left: sine.clone(), right: sine.clone() };
        let mut b = mk();
        let (a, z) = stretch_pitch(&mut b, 0, rate as usize, 2.0, 0.0, false);
        assert_eq!((a, z, b.frames()), (0, 2 * rate as usize, 2 * rate as usize));
        let mid = &b.left[20000..60000];
        assert!(at_hz(mid, 440.0, rate) > 0.3, "the pitch stays: {}", at_hz(mid, 440.0, rate));
        let mut b = mk();
        stretch_pitch(&mut b, 0, rate as usize, 1.0, 12.0, false);
        assert_eq!(b.frames(), rate as usize);
        let mid = &b.left[8000..36000];
        assert!(at_hz(mid, 880.0, rate) > 0.3 && at_hz(mid, 440.0, rate) < 0.1, "an octave up: {} {}", at_hz(mid, 880.0, rate), at_hz(mid, 440.0, rate));
        // With formants kept, a harmonic tone (a voice-like one) still goes up an octave.
        let rich: Vec<f32> = (0..rate as usize).map(|i| (1..=8).map(|k| (2.0 * PI * 220.0 * k as f32 * i as f32 / rate as f32).sin() / k as f32).sum::<f32>() * 0.3).collect();
        let mut f = Buf { rate, left: rich.clone(), right: rich };
        stretch_pitch(&mut f, 0, rate as usize, 1.0, 12.0, true);
        let fm = &f.left[8000..36000];
        assert!(at_hz(fm, 440.0, rate) > 3.0 * at_hz(fm, 220.0, rate), "{} {}", at_hz(fm, 440.0, rate), at_hz(fm, 220.0, rate));
        assert!(rms(fm) > 0.1);
        // A part: the rest follows.
        let mut b = mk();
        stretch_pitch(&mut b, 10000, 20000, 0.5, 0.0, false);
        assert_eq!(b.frames(), rate as usize - 5000);
    }

    #[test]
    fn beat_markers_fall_on_the_beats() {
        let m = beat_markers(48000, 120.0, 1000, 100000, 4);
        assert_eq!(m[0], (1000, true));
        assert_eq!(m[1], (25000, false));
        assert_eq!(m[4], (97000, true));
        assert_eq!(m.len(), 5);
        assert!(beat_markers(48000, 0.0, 0, 1000, 4).is_empty());
    }
}
