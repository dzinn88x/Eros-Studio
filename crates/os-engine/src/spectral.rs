// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Spectral compression for `.eaudio` (`eaudio`, codec `mdct1`): a lossy transform codec written for Eros Studio.
//!
//! - The sound is turned into mid and side (`(l+r)/sqrt 2`, `(l-r)/sqrt 2`) and cut into blocks of 2048 samples that
//!   overlap by half, windowed with a sine window, each turned into 1024 spectral coefficients by an MDCT (orthonormal,
//!   so the error of a coefficient is the error in the sound).
//! - Each coefficient is divided by one fixed `step` (`2^-step_exp`) and rounded: the noise added is flat, about
//!   `step / sqrt 12` rms (step_exp 13: -89 dBFS), whatever the sound. Parts of the spectrum with no energy above the
//!   step (the highs of most sounds, silence) become zeros, which is where the size goes.
//! - The integers are coded in bands of 16 with an adaptive Rice code (the band's best parameter in 5 bits; 31 = all zeros).
//!
//! Decoding checks every length it reads and refuses damaged data instead of panicking.

use std::f64::consts::PI;

/// Coefficients per block.
const M: usize = 1024;
/// Window length.
const N: usize = 2 * M;
/// Coefficients per Rice band.
const BAND: usize = 16;
/// The band marker for "all zeros".
const ZERO_BAND: u32 = 31;
/// The largest Rice parameter used.
const MAX_K: u32 = 24;
/// The fewest bits a block can take (two channels of all-zero bands): the longest a header's frame count may be for its data.
const MIN_BLOCK_BITS: usize = 2 * (M / BAND) * 5;

/// The most frames a block count of `data_len` bytes can hold.
pub fn max_frames(data_len: usize) -> usize {
    (data_len * 8 / MIN_BLOCK_BITS).saturating_mul(M)
}

struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl BitWriter {
    fn put(&mut self, v: u64, bits: u32) {
        debug_assert!(bits <= 32);
        self.acc |= (v & ((1u64 << bits) - 1)) << self.n;
        self.n += bits;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    n: u32,
}

impl BitReader<'_> {
    fn get(&mut self, bits: u32) -> Result<u32, String> {
        while self.n < bits {
            let b = *self.data.get(self.pos).ok_or("the spectral data is cut short")?;
            self.pos += 1;
            self.acc |= u64::from(b) << self.n;
            self.n += 8;
        }
        let v = (self.acc & ((1u64 << bits) - 1)) as u32;
        self.acc >>= bits;
        self.n -= bits;
        Ok(v)
    }
}

/// A radix-2 complex FFT of fixed size `N`.
struct Fft {
    cos: Vec<f64>,
    sin: Vec<f64>,
    rev: Vec<usize>,
}

impl Fft {
    fn new() -> Fft {
        let bits = N.trailing_zeros();
        Fft {
            cos: (0..N / 2).map(|i| (2.0 * PI * i as f64 / N as f64).cos()).collect(),
            sin: (0..N / 2).map(|i| (2.0 * PI * i as f64 / N as f64).sin()).collect(),
            rev: (0..N).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect(),
        }
    }

    /// `sum x[n] e^(-+ i 2 pi n k / N)`: minus for the forward transform, plus for the inverse (no scaling).
    fn run(&self, re: &mut [f64], im: &mut [f64], inverse: bool) {
        for i in 0..N {
            let j = self.rev[i];
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let sign = if inverse { 1.0 } else { -1.0 };
        let mut len = 2;
        while len <= N {
            let (half, step) = (len / 2, N / len);
            for start in (0..N).step_by(len) {
                for k in 0..half {
                    let (c, s) = (self.cos[k * step], sign * self.sin[k * step]);
                    let (a, b) = (start + k, start + k + half);
                    let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                    (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                    (re[a], im[a]) = (re[a] + tr, im[a] + ti);
                }
            }
            len *= 2;
        }
    }
}

/// The MDCT of `N`-sample blocks into `M` coefficients and back, orthonormal with the sine window.
struct Mdct {
    fft: Fft,
    window: Vec<f64>,
    pre: Vec<(f64, f64)>,
    post: Vec<(f64, f64)>,
    ipre: Vec<(f64, f64)>,
    ipost: Vec<(f64, f64)>,
    scale: f64,
    re: Vec<f64>,
    im: Vec<f64>,
}

impl Mdct {
    fn new() -> Mdct {
        let n0 = 0.5 + N as f64 / 4.0;
        let cis = |a: f64| (a.cos(), a.sin());
        Mdct {
            fft: Fft::new(),
            window: (0..N).map(|i| (PI * (i as f64 + 0.5) / N as f64).sin()).collect(),
            pre: (0..N).map(|n| cis(-PI * n as f64 / N as f64)).collect(),
            post: (0..M).map(|k| cis(-2.0 * PI * n0 * (k as f64 + 0.5) / N as f64)).collect(),
            ipre: (0..M).map(|k| cis(2.0 * PI * n0 * k as f64 / N as f64)).collect(),
            ipost: (0..N).map(|n| cis(PI * (n as f64 + n0) / N as f64)).collect(),
            scale: (2.0 / M as f64).sqrt(),
            re: vec![0.0; N],
            im: vec![0.0; N],
        }
    }

    /// `x` (`N` samples) to `out` (`M` coefficients).
    fn forward(&mut self, x: &[f64], out: &mut [f64]) {
        for n in 0..N {
            let v = x[n] * self.window[n];
            (self.re[n], self.im[n]) = (v * self.pre[n].0, v * self.pre[n].1);
        }
        self.fft.run(&mut self.re, &mut self.im, false);
        for k in 0..M {
            out[k] = (self.re[k] * self.post[k].0 - self.im[k] * self.post[k].1) * self.scale;
        }
    }

    /// `coefs` (`M`) to `out` (`N` windowed samples to overlap-add).
    fn inverse(&mut self, coefs: &[f64], out: &mut [f64]) {
        for k in 0..N {
            (self.re[k], self.im[k]) = if k < M { (coefs[k] * self.ipre[k].0, coefs[k] * self.ipre[k].1) } else { (0.0, 0.0) };
        }
        self.fft.run(&mut self.re, &mut self.im, true);
        for n in 0..N {
            out[n] = (self.re[n] * self.ipost[n].0 - self.im[n] * self.ipost[n].1) * self.scale * self.window[n];
        }
    }
}

fn zigzag(q: i32) -> u32 {
    ((q << 1) ^ (q >> 31)) as u32
}

fn unzigzag(u: u32) -> i32 {
    ((u >> 1) as i32) ^ -((u & 1) as i32)
}

fn band_bits(u: &[u32], k: u32) -> u64 {
    u.iter().map(|&v| if (v >> k) < 32 { u64::from(v >> k) + 1 + u64::from(k) } else { 32 + 32 }).sum()
}

fn put_band(w: &mut BitWriter, q: &[i32]) {
    if q.iter().all(|&v| v == 0) {
        return w.put(u64::from(ZERO_BAND), 5);
    }
    let u: Vec<u32> = q.iter().map(|&v| zigzag(v)).collect();
    let k = (0..=MAX_K).min_by_key(|&k| band_bits(&u, k)).unwrap_or(0);
    w.put(u64::from(k), 5);
    for &v in &u {
        let quot = v >> k;
        if quot < 32 {
            for _ in 0..quot {
                w.put(1, 1);
            }
            w.put(0, 1);
            w.put(u64::from(v & ((1u32 << k) - 1)), k);
        } else {
            // An escape: 32 ones, then the value whole.
            for _ in 0..32 {
                w.put(1, 1);
            }
            w.put(u64::from(v), 32);
        }
    }
}

fn get_band(r: &mut BitReader, out: &mut [i32]) -> Result<(), String> {
    let k = r.get(5)?;
    if k == ZERO_BAND {
        out.fill(0);
        return Ok(());
    }
    if k > MAX_K {
        return Err("the spectral data is damaged".into());
    }
    for o in out.iter_mut() {
        let mut quot = 0u32;
        while r.get(1)? == 1 {
            quot += 1;
            if quot == 32 {
                break;
            }
        }
        let v = if quot == 32 { r.get(32)? } else { (quot << k) | r.get(k)? };
        *o = unzigzag(v);
    }
    Ok(())
}

/// The blocks a sound of `frames` takes: one more than its length in blocks, the first one half before the start.
fn blocks(frames: usize) -> usize {
    frames.div_ceil(M) + 1
}

/// Compresses `left` / `right` with a step of `2^-step_exp`.
pub fn encode(left: &[f32], right: &[f32], step_exp: u8) -> Vec<u8> {
    let mut e = Encoder::new(step_exp);
    e.push(left, right);
    let mut out = e.take();
    out.extend(e.finish());
    out
}

/// The encoder as a stream: frames are pushed as they come, the finished bytes are taken as they are made, and only
/// two blocks of the sound are held (a take of any length needs the same memory). Its bytes are those of `encode`.
pub struct Encoder {
    inv: f64,
    mdct: Mdct,
    w: BitWriter,
    /// Mid and side, from the first sample of the block next to be coded (one block of zeros stands in front).
    ch: [Vec<f64>; 2],
    frames: usize,
    block: usize,
    coef: Vec<f64>,
    q: Vec<i32>,
}

impl Encoder {
    pub fn new(step_exp: u8) -> Encoder {
        Encoder {
            inv: f64::from(1u32 << step_exp.min(30)),
            mdct: Mdct::new(),
            w: BitWriter { out: Vec::new(), acc: 0, n: 0 },
            ch: [vec![0.0; M], vec![0.0; M]],
            frames: 0,
            block: 0,
            coef: vec![0.0; M],
            q: vec![0; M],
        }
    }

    /// Frames pushed so far.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Adds frames (the shorter of the two slices counts).
    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        let root2 = std::f64::consts::FRAC_1_SQRT_2;
        for (&l, &r) in left.iter().zip(right) {
            let (l, r) = (f64::from(l), f64::from(r));
            self.ch[0].push((l + r) * root2);
            self.ch[1].push((l - r) * root2);
            self.frames += 1;
        }
        self.run(None);
    }

    /// Codes the blocks whose samples are all in; with `total`, the rest too (the tail is silence).
    fn run(&mut self, total: Option<usize>) {
        if let Some(t) = total {
            let need = (t + 1) * M - self.block * M;
            for c in &mut self.ch {
                c.resize(need.max(c.len()), 0.0);
            }
        }
        while self.ch[0].len() >= N && total.is_none_or(|t| self.block < t) {
            for c in 0..2 {
                self.mdct.forward(&self.ch[c][..N], &mut self.coef);
                for (qv, &x) in self.q.iter_mut().zip(&self.coef) {
                    *qv = (x * self.inv).round().clamp(-1.0e9, 1.0e9) as i32;
                }
                for band in self.q.chunks(BAND) {
                    put_band(&mut self.w, band);
                }
                self.ch[c].drain(..M);
            }
            self.block += 1;
        }
    }

    /// The bytes finished so far (a part of a byte waits for the next).
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.w.out)
    }

    /// Ends the stream: the bytes left.
    pub fn finish(mut self) -> Vec<u8> {
        self.run(Some(blocks(self.frames)));
        self.w.finish()
    }
}

/// Decompresses `frames` frames of stereo from `data`.
pub fn decode(data: &[u8], frames: usize, step_exp: u8) -> Result<(Vec<f32>, Vec<f32>), String> {
    if frames > max_frames(data.len()) {
        return Err("the spectral data is too short for the frames the header names".into());
    }
    let step = 1.0 / f64::from(1u32 << step_exp.min(30));
    let mut r = BitReader { data, pos: 0, acc: 0, n: 0 };
    let mut mdct = Mdct::new();
    let len = (blocks(frames) + 1) * M;
    let mut ch = [vec![0.0f64; len], vec![0.0f64; len]];
    let (mut q, mut coef, mut out) = (vec![0i32; M], vec![0.0; M], vec![0.0; N]);
    for b in 0..blocks(frames) {
        for c in &mut ch {
            for band in q.chunks_mut(BAND) {
                get_band(&mut r, band)?;
            }
            for (x, &v) in coef.iter_mut().zip(&q) {
                *x = f64::from(v) * step;
            }
            mdct.inverse(&coef, &mut out);
            for (d, o) in c[b * M..b * M + N].iter_mut().zip(&out) {
                *d += o;
            }
        }
    }
    let root2 = std::f64::consts::FRAC_1_SQRT_2;
    let (mut left, mut right) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
    for i in 0..frames {
        let (m, s) = (ch[0][M + i], ch[1][M + i]);
        left.push(((m + s) * root2) as f32);
        right.push(((m - s) * root2) as f32);
    }
    Ok((left, right))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn music(frames: usize) -> (Vec<f32>, Vec<f32>) {
        let mut seed = 12345u32;
        let mut noise = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 8_388_608.0 - 1.0
        };
        let l = (0..frames).map(|i| 0.4 * (i as f32 * 0.05).sin() + 0.2 * (i as f32 * 0.31).sin() + 0.01 * noise()).collect();
        let r = (0..frames).map(|i| 0.4 * (i as f32 * 0.05).sin() - 0.15 * (i as f32 * 0.11).cos() + 0.01 * noise()).collect();
        (l, r)
    }

    fn snr_db(a: &[f32], b: &[f32]) -> f64 {
        let (sig, err) = a.iter().zip(b).fold((0.0, 0.0), |(s, e), (&x, &y)| (s + f64::from(x).powi(2), e + f64::from(x - y).powi(2)));
        10.0 * (sig / err.max(1e-30)).log10()
    }

    #[test]
    fn the_stream_makes_the_same_bytes_as_encode() {
        for frames in [1usize, 700, 1024, 2049, 9000] {
            let (l, r) = music(frames);
            let whole = encode(&l, &r, 13);
            let mut e = Encoder::new(13);
            let mut got = Vec::new();
            for (a, b) in l.chunks(333).zip(r.chunks(333)) {
                e.push(a, b);
                got.extend(e.take());
            }
            got.extend(e.finish());
            assert_eq!(got, whole, "{frames} frames");
        }
    }

    #[test]
    fn transform_rebuilds_the_sound() {
        // A fine step: the only error left is the transform's own.
        let (l, r) = music(5000);
        let (dl, dr) = decode(&encode(&l, &r, 24), 5000, 24).unwrap();
        assert!(snr_db(&l, &dl) > 120.0 && snr_db(&r, &dr) > 120.0, "{} {}", snr_db(&l, &dl), snr_db(&r, &dr));
    }

    #[test]
    fn default_step_is_clean_and_smaller_than_raw() {
        let (l, r) = music(100_000);
        let bytes = encode(&l, &r, 13);
        assert!(bytes.len() * 3 < l.len() * 8, "{} bytes for {} raw", bytes.len(), l.len() * 8);
        let (dl, dr) = decode(&bytes, l.len(), 13).unwrap();
        // The noise floor is about -89 dBFS: against this signal, far above 60 dB.
        assert!(snr_db(&l, &dl) > 60.0 && snr_db(&r, &dr) > 60.0, "{} {}", snr_db(&l, &dl), snr_db(&r, &dr));
    }

    #[test]
    fn silence_clicks_and_short_sounds() {
        for frames in [1, 2, 1023, 1024, 1025, 3000] {
            let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
            let (d0, _) = decode(&encode(&l, &r, 13), frames, 13).unwrap();
            assert_eq!(d0.len(), frames);
            assert!(d0.iter().all(|v| v.abs() < 1e-3));
            l[frames / 2] = 1.0;
            r[frames / 2] = -1.0;
            let (dl, dr) = decode(&encode(&l, &r, 13), frames, 13).unwrap();
            assert!((dl[frames / 2] - 1.0).abs() < 1e-3 && (dr[frames / 2] + 1.0).abs() < 1e-3);
        }
        // Silence is 5 bits a band: about 1% of the raw size.
        assert!(encode(&vec![0.0; 100_000], &vec![0.0; 100_000], 13).len() < 100_000 * 8 / 50);
    }

    #[test]
    fn damaged_data_is_an_error_not_a_panic() {
        let (l, r) = music(4000);
        let good = encode(&l, &r, 13);
        assert!(decode(&good[..good.len() / 3], 4000, 13).is_err());
        assert!(decode(&good, usize::MAX / 2, 13).is_err());
        let mut x = 77u32;
        for _ in 0..50 {
            let mut bad = good.clone();
            for _ in 0..10 {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                let at = (x >> 8) as usize % bad.len();
                bad[at] ^= (x >> 3) as u8 | 1;
            }
            let _ = decode(&bad, 4000, 13);
        }
        assert!(decode(&[], 1, 13).is_err());
    }
}
