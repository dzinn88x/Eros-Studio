// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

use astretch::Stretch;
use std::ops::{Deref, DerefMut};

struct SendStretch(Stretch<f32>);

#[allow(unsafe_code)]
unsafe impl Send for SendStretch {}

impl Deref for SendStretch {
    type Target = Stretch<f32>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for SendStretch {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

fn new_stretch(rate: u32) -> SendStretch {
    let mut st = Stretch::<f32>::from_seed(0x5EED_1234);
    st.preset_default(2, rate.max(1) as f32, false);
    SendStretch(st)
}

pub fn whole(left: &[f32], right: &[f32], rate: u32, frames: usize, transpose: f64) -> (Vec<f32>, Vec<f32>) {
    whole_formant(left, right, rate, frames, transpose, None)
}

pub fn whole_formant(left: &[f32], right: &[f32], rate: u32, frames: usize, transpose: f64, formant: Option<f64>) -> (Vec<f32>, Vec<f32>) {
    let n = left.len().min(right.len());
    if frames == 0 || n == 0 {
        return (vec![0.0; frames], vec![0.0; frames]);
    }
    let mut st = new_stretch(rate);
    st.set_transpose_factor(transpose as f32, None);
    if let Some(f) = formant {
        st.set_formant_factor(f as f32, true);
    }
    let out_n = frames.max(2 * st.output_latency() as usize + 1);
    let in_n = if out_n > frames { ((n as f64 * out_n as f64 / frames as f64).round() as usize).max(n) } else { n };
    let mut input = vec![0.0f32; in_n * 2];
    for i in 0..n {
        input[2 * i] = left[i];
        input[2 * i + 1] = right[i];
    }
    let mut out = vec![0.0f32; out_n * 2];
    exact(&mut st, &input, &mut out);
    let l = out.iter().step_by(2).take(frames).copied().collect();
    let r = out.iter().skip(1).step_by(2).take(frames).copied().collect();
    (l, r)
}

fn exact(st: &mut Stretch<f32>, input: &[f32], out: &mut [f32]) {
    let (n, frames) = (input.len() / 2, out.len() / 2);
    let (lat_in, lat_out) = (st.input_latency() as usize, st.output_latency() as usize);
    debug_assert!(frames >= 2 * lat_out, "the output is at least twice the latency");
    let mut head = vec![0.0f32; lat_in * 2];
    let m = n.min(lat_in) * 2;
    head[..m].copy_from_slice(&input[..m]);
    st.seek(&head, n as f32 / frames as f32);
    let mut rest = vec![0.0f32; n * 2];
    if n > lat_in {
        rest[..(n - lat_in) * 2].copy_from_slice(&input[lat_in * 2..]);
    }
    st.process(&rest, &mut *out);
    for i in 0..(frames - lat_out).min(lat_out) {
        for c in 0..2 {
            out[(i + lat_out) * 2 + c] -= out[(lat_out - 1 - i) * 2 + c];
        }
    }
    out.copy_within(lat_out * 2.., 0);
    st.flush(&mut out[(frames - lat_out) * 2..], n as f32 / frames as f32);
}

pub struct Stream {
    st: SendStretch,
    rate: u32,
    out: Vec<f32>,
}

impl Stream {
    pub fn new(rate: u32) -> Stream {
        Stream { st: new_stretch(rate), rate, out: Vec::new() }
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn lead(&self) -> usize {
        self.st.input_latency() as usize
    }
    pub fn delay(&self) -> usize {
        self.st.output_latency() as usize
    }
    pub fn history(&self) -> usize {
        ((f64::from(self.rate) * 0.15).ceil() as usize).saturating_sub(self.lead())
    }
    pub fn interval(&self) -> usize {
        (f64::from(self.rate) * 0.03).round() as usize
    }
    pub fn start(&mut self, ahead: &[f32], speed: f64) {
        self.st.reset();
        self.st.seek(ahead, speed as f32);
    }
    pub fn set_transpose(&mut self, factor: f64) {
        self.st.set_transpose_factor(factor as f32, None);
    }
    pub fn process(&mut self, input: &[f32], left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        if self.out.len() < n * 2 {
            self.out.resize(n * 2, 0.0);
        }
        let out = &mut self.out[..n * 2];
        self.st.process(&input[..input.len() / 2 * 2], &mut *out);
        for i in 0..n {
            left[i] = out[2 * i];
            right[i] = out[2 * i + 1];
        }
    }
}
