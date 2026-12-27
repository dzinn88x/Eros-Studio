// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! What a sample is in: its tempo and its key, estimated for the sampler's title bar and its Pitch and Time menus.
//!
//! - **Tempo**: [`crate::transients::find_beats`] (onset strengths scored over 60..200 BPM), taken into 60..180 BPM by
//!   halving or doubling; a sound with no clear hits gets the tempo that makes it a whole number of bars
//!   ([`crate::transients::guess_tempo`]).
//! - **Key**: a chromagram (the 12 pitch classes' share of the spectrum between 55 and 2000 Hz, over the first 60 s),
//!   correlated with the Krumhansl-Schmuckler major and minor profiles (the published probe-tone ratings) at each of
//!   the 12 tonics; the best of the 24 wins. A sound with no pitched content has no key.

use std::f64::consts::PI;

/// A key: its tonic (0 = C .. 11 = B) and mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub root: u8,
    pub minor: bool,
}

const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

impl Key {
    /// "F# Minor".
    pub fn name(&self) -> String {
        format!("{} {}", NAMES[usize::from(self.root % 12)], if self.minor { "Minor" } else { "Major" })
    }

    /// The tonic's name: "F#".
    pub fn root_name(&self) -> &'static str {
        NAMES[usize::from(self.root % 12)]
    }

    /// The key with the same notes and the other tonic: C Minor and D# Major.
    pub fn relative(&self) -> Key {
        if self.minor { Key { root: (self.root + 3) % 12, minor: false } } else { Key { root: (self.root + 9) % 12, minor: true } }
    }

    /// The fewest semitones (−6..=6) that move this key's notes onto `target`'s: the target is taken in this key's mode
    /// first (D# major is C minor's notes), so a relative key needs no move.
    pub fn semitones_to(&self, target: Key) -> i32 {
        let target = if target.minor == self.minor { target } else { target.relative() };
        let d = (i32::from(target.root) - i32::from(self.root)).rem_euclid(12);
        if d > 6 { d - 12 } else { d }
    }
}

/// A sample's estimated tempo (BPM, 60..180) and key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Analysis {
    pub bpm: Option<f32>,
    pub key: Option<Key>,
}

/// Analyses the stereo sound `left` / `right` at `rate` Hz.
pub fn analyze(left: &[f32], right: &[f32], rate: u32) -> Analysis {
    Analysis { bpm: tempo(left, right, rate), key: key(left, right, rate) }
}

/// The tempo, folded into 60..180.
pub fn tempo(left: &[f32], right: &[f32], rate: u32) -> Option<f32> {
    let n = left.len().min(right.len());
    if n == 0 || rate == 0 {
        return None;
    }
    let mut bpm = match crate::transients::find_beats(left, right, rate) {
        Some(b) => b.bpm,
        None => f64::from(crate::transients::guess_tempo(n, rate).1),
    };
    if !bpm.is_finite() || bpm <= 0.0 {
        return None;
    }
    while bpm > 180.0 {
        bpm /= 2.0;
    }
    while bpm < 60.0 {
        bpm *= 2.0;
    }
    Some(bpm as f32)
}

const MAJOR: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

/// The key, `None` for a sound with no pitched content (silence, noise).
pub fn key(left: &[f32], right: &[f32], rate: u32) -> Option<Key> {
    let chroma = chromagram(left, right, rate)?;
    let mut best: Option<(f64, Key)> = None;
    for minor in [false, true] {
        let profile = if minor { &MINOR } else { &MAJOR };
        for root in 0..12u8 {
            let rotated: Vec<f64> = (0..12).map(|i| profile[(i + 12 - usize::from(root)) % 12]).collect();
            let r = correlation(&chroma, &rotated);
            if best.is_none_or(|(b, _)| r > b) {
                best = Some((r, Key { root, minor }));
            }
        }
    }
    best.map(|(_, k)| k)
}

fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let (ma, mb) = (a.iter().sum::<f64>() / 12.0, b.iter().sum::<f64>() / 12.0);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma).powi(2);
        bb += (y - mb).powi(2);
    }
    if aa <= 0.0 || bb <= 0.0 { 0.0 } else { ab / (aa * bb).sqrt() }
}

/// The window (frames) of the analysis' spectra and how far apart they lie, at the sample's rate.
const WINDOW: usize = 8192;
const HOP: usize = 4096;
const MAX_SECS: f64 = 60.0;

/// The 12 pitch classes' (C first) summed magnitude; `None` when the sound is too quiet or too short to have any.
fn chromagram(left: &[f32], right: &[f32], rate: u32) -> Option<Vec<f64>> {
    let n = left.len().min(right.len()).min((MAX_SECS * f64::from(rate)) as usize);
    if n < WINDOW || rate < 8000 {
        return None;
    }
    let hann: Vec<f64> = (0..WINDOW).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / WINDOW as f64).cos()).collect();
    let mut chroma = [0.0f64; 12];
    let (mut re, mut im) = (vec![0.0f64; WINDOW], vec![0.0f64; WINDOW]);
    let bin_hz = f64::from(rate) / WINDOW as f64;
    // The pitch class of each bin between 55 and 2000 Hz (C = 0), with the bin's distance from the semitone's centre
    // taken as no weight: a window of 8192 frames resolves a semitone from about 200 Hz up.
    let class: Vec<Option<usize>> = (0..WINDOW / 2)
        .map(|k| {
            let hz = k as f64 * bin_hz;
            (55.0..=2000.0).contains(&hz).then(|| ((12.0 * (hz / 440.0).log2()).round() as i64 + 9).rem_euclid(12) as usize)
        })
        .collect();
    let mut frames = 0usize;
    let mut start = 0;
    while start + WINDOW <= n {
        for i in 0..WINDOW {
            re[i] = f64::from(left[start + i] + right[start + i]) * 0.5 * hann[i];
            im[i] = 0.0;
        }
        fft(&mut re, &mut im);
        let mut frame = [0.0f64; 12];
        for (k, c) in class.iter().enumerate() {
            if let Some(c) = c {
                // Magnitude: the fundamentals, which carry the key, outweigh the overtones.
                frame[*c] += (re[k] * re[k] + im[k] * im[k]).sqrt();
            }
        }
        let total: f64 = frame.iter().sum();
        if total > 1e-6 {
            for (c, f) in chroma.iter_mut().zip(frame) {
                *c += f / total;
            }
            frames += 1;
        }
        start += HOP;
    }
    (frames > 0).then(|| chroma.to_vec())
}

/// In-place radix-2 FFT (`re.len()` a power of two).
pub(crate) fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                (cr, ci) = (cr * wr - ci * wi, cr * wi + ci * wr);
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notes (MIDI numbers) played one after another, each `secs` long, as a sine with two overtones.
    fn melody(notes: &[i32], secs: f64, rate: u32) -> Vec<f32> {
        let per = (secs * f64::from(rate)) as usize;
        let mut x = Vec::new();
        for &m in notes {
            let hz = 440.0 * 2f64.powf(f64::from(m - 69) / 12.0);
            for i in 0..per {
                let t = i as f64 / f64::from(rate);
                let v = (2.0 * PI * hz * t).sin() + 0.4 * (2.0 * PI * 2.0 * hz * t).sin() + 0.2 * (2.0 * PI * 3.0 * hz * t).sin();
                x.push((v * 0.25) as f32);
            }
        }
        x
    }

    #[test]
    fn finds_a_major_and_a_minor_scale() {
        let rate = 44100;
        // C major: C D E F G A B C, the tonic and the fifth repeated.
        let major = melody(&[60, 64, 67, 62, 65, 69, 67, 71, 72, 64, 67, 60, 67, 60], 0.4, rate);
        assert_eq!(key(&major, &major, rate), Some(Key { root: 0, minor: false }));
        // A minor (natural): A C E, D F A, E G# B, A.
        let minor = melody(&[57, 60, 64, 62, 65, 69, 64, 68, 71, 57, 60, 64, 57, 69], 0.4, rate);
        assert_eq!(key(&minor, &minor, rate), Some(Key { root: 9, minor: true }));
        // F# minor, a tritone from C: the tonic's name and mode.
        let fs = melody(&[54, 57, 61, 59, 62, 66, 61, 65, 68, 54, 57, 61, 54, 66], 0.4, rate);
        let k = key(&fs, &fs, rate).unwrap();
        assert_eq!((k.root_name(), k.name().as_str()), ("F#", "F# Minor"));
    }

    #[test]
    fn silence_and_short_sounds_have_no_key() {
        assert_eq!(key(&vec![0.0; 44100], &vec![0.0; 44100], 44100), None);
        assert_eq!(key(&[0.5; 100], &[0.5; 100], 44100), None);
    }

    #[test]
    fn semitones_to_takes_the_relative_key_and_the_shortest_way() {
        let c_minor = Key { root: 0, minor: true };
        let ds_major = Key { root: 3, minor: false };
        assert_eq!(c_minor.relative(), ds_major);
        assert_eq!(ds_major.relative(), c_minor);
        // C minor is D# major's notes: nothing to move.
        assert_eq!(c_minor.semitones_to(ds_major), 0);
        // F# minor into C minor: 6 down or up; into A minor (its relative C major's tonic): 3 up.
        assert_eq!(Key { root: 6, minor: true }.semitones_to(Key { root: 9, minor: true }), 3);
        assert_eq!(Key { root: 9, minor: true }.semitones_to(Key { root: 6, minor: true }), -3);
        // 7 up is 5 down.
        assert_eq!(Key { root: 0, minor: false }.semitones_to(Key { root: 7, minor: false }), -5);
        for a in 0..24u8 {
            for b in 0..24u8 {
                let (ka, kb) = (Key { root: a % 12, minor: a >= 12 }, Key { root: b % 12, minor: b >= 12 });
                assert!((-6..=6).contains(&ka.semitones_to(kb)));
            }
        }
    }

    #[test]
    fn tempo_of_hits_and_of_a_loop() {
        let rate = 44100u32;
        // Hits every beat at 124 BPM for 8 beats.
        let beat = (60.0 / 124.0 * f64::from(rate)) as usize;
        let mut x = vec![0f32; beat * 8 + 4000];
        let mut seed = 7u32;
        for b in 0..8 {
            for i in 0..1800 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let r = (seed >> 9) as f32 / (1u32 << 23) as f32 * 2.0 - 1.0;
                x[b * beat + i] += r * 0.6 * (-(i as f32) / 350.0).exp();
            }
        }
        let t = tempo(&x, &x, rate).unwrap();
        assert!((t - 124.0).abs() < 2.0, "{t}");
        // Nothing to find: a whole number of bars (a 4/4 two-second loop is 120 BPM).
        let flat = vec![0.0f32; 88200];
        assert_eq!(tempo(&flat, &flat, 44100), Some(120.0));
        assert_eq!(tempo(&[], &[], 44100), None);
    }
}
