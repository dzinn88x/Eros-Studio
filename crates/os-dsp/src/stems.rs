// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Stem separation, the parts that are not the network: resampling, cutting a sound into overlapping
//! segments and adding the answers back with a smooth window, and the STFT/ISTFT pair a hybrid
//! Demucs-style model takes and gives. The network itself is run by the caller through a closure.

use crate::tone::Fft;

/// The rate Demucs models are trained at.
pub const MODEL_RATE: u32 = 44100;

/// Resamples one channel from `from` to `to` Hz with a Lanczos-8 kernel (the cut-off follows the lower rate).
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let ratio = f64::from(to) / f64::from(from);
    let n = (x.len() as f64 * ratio).round() as usize;
    let cut = ratio.min(1.0);
    let a = 8.0_f64;
    let width = a / cut;
    let sinc = |t: f64| if t.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * t).sin() / (std::f64::consts::PI * t) };
    (0..n)
        .map(|i| {
            let c = i as f64 / ratio;
            let lo = (c - width).ceil().max(0.0) as usize;
            let hi = ((c + width).floor() as usize).min(x.len() - 1);
            let (mut acc, mut wsum) = (0.0_f64, 0.0_f64);
            for (j, &v) in x.iter().enumerate().take(hi + 1).skip(lo) {
                let t = (j as f64 - c) * cut;
                let w = sinc(t) * sinc(t / a);
                acc += f64::from(v) * w;
                wsum += w;
            }
            if wsum.abs() > 1e-9 { (acc / wsum) as f32 } else { 0.0 }
        })
        .collect()
}

/// Where each segment of a `total`-frame sound starts, `seg` frames long, neighbours sharing `overlap` frames.
pub fn starts(total: usize, seg: usize, overlap: usize) -> Vec<usize> {
    let hop = seg.saturating_sub(overlap).max(1);
    let mut v = vec![0];
    while v.last().is_some_and(|&s| s + seg < total) {
        let next = v.last().copied().unwrap_or(0) + hop;
        v.push(next);
    }
    v
}

/// The weight of frame `i` of a `seg`-frame segment: a Hann-like ramp that never reaches zero, so the very
/// first and last frames of the sound are still covered.
fn weight(i: usize, seg: usize, overlap: usize) -> f32 {
    let ramp = overlap.max(1);
    let edge = i.min(seg - 1 - i);
    if edge >= ramp {
        1.0
    } else {
        let t = (edge as f32 + 0.5) / ramp as f32;
        0.5 - 0.5 * (std::f32::consts::PI * t).cos() + 1e-4
    }
}

/// Separates a stereo sound into `stems` stereo sounds. `run` gets one segment (left then right, `2 * seg`
/// values) and gives back `stems` segments (each left then right). Its error stops the work; `progress`
/// gets 0..=1 after each segment and may return `false` to cancel.
pub fn separate(
    left: &[f32],
    right: &[f32],
    seg: usize,
    overlap: usize,
    stems: usize,
    mut run: impl FnMut(&[f32]) -> Result<Vec<Vec<f32>>, String>,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Vec<(Vec<f32>, Vec<f32>)>, String> {
    let total = left.len().min(right.len());
    if total == 0 {
        return Err("the sound is empty".into());
    }
    let overlap = overlap.min(seg / 2);
    let mut out: Vec<(Vec<f32>, Vec<f32>)> = vec![(vec![0.0; total], vec![0.0; total]); stems];
    let mut wsum = vec![0.0_f32; total];
    let plan = starts(total, seg, overlap);
    for (k, &s) in plan.iter().enumerate() {
        let n = seg.min(total - s);
        let mut input = vec![0.0_f32; 2 * seg];
        input[..n].copy_from_slice(&left[s..s + n]);
        input[seg..seg + n].copy_from_slice(&right[s..s + n]);
        let got = run(&input)?;
        if got.len() != stems || got.iter().any(|g| g.len() != 2 * seg) {
            return Err(format!("the model gave {} stems of the wrong size (wanted {stems} of {})", got.len(), 2 * seg));
        }
        for i in 0..n {
            let w = weight(i, seg, overlap);
            wsum[s + i] += w;
            for (o, g) in out.iter_mut().zip(&got) {
                o.0[s + i] += g[i] * w;
                o.1[s + i] += g[seg + i] * w;
            }
        }
        if !progress((k + 1) as f32 / plan.len() as f32) {
            return Err("cancelled".into());
        }
    }
    for (i, w) in wsum.iter().enumerate() {
        let inv = if *w > 1e-9 { 1.0 / w } else { 0.0 };
        for o in &mut out {
            o.0[i] *= inv;
            o.1[i] *= inv;
        }
    }
    Ok(out)
}

/// The STFT a hybrid Demucs takes: periodic Hann window, reflect padding of `n_fft / 2` (so frame `t` is centred
/// on sample `t * hop`), scaled by `1 / sqrt(n_fft)`.
pub struct Stft {
    pub n_fft: usize,
    pub hop: usize,
    /// Frame `t` is centred on sample `t * hop + shift` (Demucs: `hop / 2`).
    pub shift: isize,
    fft: Fft,
    win: Vec<f32>,
}

impl Stft {
    pub fn new(n_fft: usize, hop: usize) -> Stft {
        let win = (0..n_fft).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n_fft as f32).cos()).collect();
        Stft { n_fft, hop, shift: 0, fft: Fft::new(n_fft), win }
    }

    /// Bins kept: `n_fft / 2` (the Nyquist bin is dropped, as Demucs does).
    /// The same with frames centred `shift` samples later.
    pub fn shifted(mut self, shift: isize) -> Stft {
        self.shift = shift;
        self
    }

    pub fn bins(&self) -> usize {
        self.n_fft / 2
    }

    pub fn frames(&self, len: usize) -> usize {
        len.div_ceil(self.hop)
    }

    /// `(re, im)`, each `frames * bins` frame-major.
    pub fn forward(&self, x: &[f32]) -> (Vec<f32>, Vec<f32>) {
        let (n, pad) = (self.n_fft, self.n_fft / 2);
        let frames = self.frames(x.len());
        let at = |i: isize| -> f32 {
            let len = x.len() as isize;
            let mut j = i;
            if j < 0 {
                j = -j;
            }
            if j >= len {
                j = 2 * (len - 1) - j;
            }
            x.get(j.clamp(0, len - 1) as usize).copied().unwrap_or(0.0)
        };
        let scale = 1.0 / (n as f32).sqrt();
        let (mut re_out, mut im_out) = (vec![0.0; frames * self.bins()], vec![0.0; frames * self.bins()]);
        let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
        for t in 0..frames {
            let start = (t * self.hop) as isize + self.shift - pad as isize;
            for i in 0..n {
                re[i] = at(start + i as isize) * self.win[i];
                im[i] = 0.0;
            }
            self.fft.run(&mut re, &mut im);
            for b in 0..self.bins() {
                re_out[t * self.bins() + b] = re[b] * scale;
                im_out[t * self.bins() + b] = im[b] * scale;
            }
        }
        (re_out, im_out)
    }

    /// The overlap-add inverse for `len` samples (the Nyquist bin taken as zero).
    pub fn inverse(&self, re_in: &[f32], im_in: &[f32], len: usize) -> Vec<f32> {
        let (n, pad, bins) = (self.n_fft, self.n_fft / 2, self.bins());
        let frames = re_in.len() / bins;
        let mut out = vec![0.0_f32; len + n];
        let mut norm = vec![0.0_f32; len + n];
        let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
        let scale = (n as f32).sqrt() / n as f32;
        for t in 0..frames {
            re.fill(0.0);
            im.fill(0.0);
            for b in 0..bins {
                // An inverse FFT through the forward one: conjugate in, conjugate out.
                re[b] = re_in[t * bins + b];
                im[b] = -im_in[t * bins + b];
                if b > 0 {
                    re[n - b] = re_in[t * bins + b];
                    im[n - b] = im_in[t * bins + b];
                }
            }
            self.fft.run(&mut re, &mut im);
            let start = (t * self.hop) as isize + self.shift - pad as isize;
            for i in 0..n {
                let p = start + i as isize;
                if p >= 0 && (p as usize) < len {
                    let w = self.win[i];
                    out[p as usize] += re[i] * scale * w;
                    norm[p as usize] += w * w;
                }
            }
        }
        out.truncate(len);
        for (o, w) in out.iter_mut().zip(&norm) {
            if *w > 1e-6 {
                *o /= w;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, f: f32, rate: f32) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * f * std::f32::consts::TAU / rate).sin() * 0.5).collect()
    }

    #[test]
    fn resampling_keeps_the_length_ratio_and_the_tone() {
        let x = tone(48000, 440.0, 48000.0);
        let y = resample(&x, 48000, 44100);
        assert_eq!(y.len(), 44100);
        let want = tone(44100, 440.0, 44100.0);
        let err = y.iter().zip(&want).skip(200).take(43000).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 0.01, "{err}");
        assert_eq!(resample(&x, 48000, 48000), x);
    }

    #[test]
    fn segments_cover_the_sound_with_overlap() {
        assert_eq!(starts(100, 100, 10), vec![0]);
        let s = starts(1000, 300, 50);
        assert_eq!(s[0], 0);
        assert!(s.last().unwrap() + 300 >= 1000);
        assert!(s.windows(2).all(|w| w[1] - w[0] == 250));
    }

    #[test]
    fn a_split_into_two_stems_adds_back_to_the_sound() {
        let l = tone(5000, 220.0, 44100.0);
        let r = tone(5000, 330.0, 44100.0);
        // "Model": half the signal to each stem.
        let out = separate(&l, &r, 1500, 300, 2, |inp| Ok(vec![inp.iter().map(|v| v * 0.5).collect(), inp.iter().map(|v| v * 0.5).collect()]), |_| true).unwrap();
        for i in 0..5000 {
            assert!((out[0].0[i] + out[1].0[i] - l[i]).abs() < 1e-4, "{i}");
            assert!((out[0].1[i] + out[1].1[i] - r[i]).abs() < 1e-4, "{i}");
        }
    }

    #[test]
    fn a_bad_answer_and_a_cancel_stop_the_work() {
        let l = vec![0.1; 3000];
        assert!(separate(&l, &l, 1000, 100, 2, |_| Ok(vec![vec![0.0; 10]]), |_| true).is_err());
        assert_eq!(separate(&l, &l, 1000, 100, 1, |i| Ok(vec![i.to_vec()]), |_| false).unwrap_err(), "cancelled");
        assert!(separate(&[], &[], 1000, 100, 1, |i| Ok(vec![i.to_vec()]), |_| true).is_err());
    }

    #[test]
    fn the_stft_comes_back() {
        let st = Stft::new(1024, 256);
        let x = tone(6000, 523.0, 44100.0);
        let (re, im) = st.forward(&x);
        assert_eq!(re.len(), st.frames(6000) * st.bins());
        let y = st.inverse(&re, &im, x.len());
        let err = x.iter().zip(&y).skip(600).take(4800).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 2e-3, "{err}");
        let sh = Stft::new(1024, 256).shifted(128);
        let (re, im) = sh.forward(&x);
        let y = sh.inverse(&re, &im, x.len());
        let err = x.iter().zip(&y).skip(600).take(4800).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 2e-3, "shifted {err}");
    }
}
