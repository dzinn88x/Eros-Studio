// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Stem separation with a Demucs-style ONNX model (htdemucs), run by `tract` (pure Rust, no C++ runtime).
//!
//! The model's shape is read from the file: one input is the waveform `[1, 2, T]`; a second input, if there is one,
//! is the complex spectrogram as channels `[1, 4, F, frames]` (left re/im, right re/im) that the hybrid
//! Demucs takes. The answers are told by rank: `[1, S, 2, T]` is the time branch, `[1, S, 4, F, frames]` the
//! spectral one, which is turned back with the inverse STFT and added. Stem names and order are those of
//! htdemucs: drums, bass, other, vocals. Everything here runs off the audio thread, in whatever thread calls it.

use std::path::{Path, PathBuf};

use os_dsp::stems::{self, Stft, MODEL_RATE};
use tract_onnx::prelude::*;

/// The stems an htdemucs model gives, in its order.
pub const NAMES: [&str; 4] = ["Drums", "Bass", "Other", "Vocals"];

type Plan = Arc<TypedRunnableModel>;

/// A model loaded from an `.onnx` file.
pub struct Model {
    plan: Plan,
    /// Frames of one segment.
    pub seg: usize,
    /// Whether the model also takes the spectrogram.
    hybrid: bool,
    /// Frames of the spectrogram, bins of it.
    spec: (usize, usize),
    pub stems: usize,
}

const N_FFT: usize = 4096;
const HOP: usize = 1024;

fn e<T: std::fmt::Display>(what: &str) -> impl FnOnce(T) -> String + '_ {
    move |x| format!("{what}: {x}")
}

fn dims(f: &TypedFact) -> Vec<usize> {
    f.shape.iter().map(|d| d.to_i64().map_or(0, |v| v as usize)).collect()
}

impl Model {
    pub fn load(path: &Path) -> Result<Model, String> {
        let plan = tract_onnx::onnx()
            .model_for_path(path)
            .map_err(e("the model"))?
            .into_optimized()
            .map_err(e("optimizing the model"))?
            .into_runnable()
            .map_err(e("preparing the model"))?;
        let model = plan.model();
        let inputs: Vec<Vec<usize>> = model.input_outlets().map_err(e("inputs"))?.iter().map(|o| dims(model.outlet_fact(*o).unwrap())).collect();
        let outputs: Vec<Vec<usize>> = model.output_outlets().map_err(e("outputs"))?.iter().map(|o| dims(model.outlet_fact(*o).unwrap())).collect();
        let wave = inputs.iter().find(|d| d.len() == 3).ok_or("the model has no [1, 2, T] input")?;
        if wave[1] != 2 || wave[2] == 0 {
            return Err(format!("the waveform input must be [1, 2, T] with a fixed T, this one is {wave:?}"));
        }
        let spec = inputs.iter().find(|d| d.len() == 4);
        let stems = outputs
            .iter()
            .find(|d| d.len() == 4)
            .or_else(|| outputs.iter().find(|d| d.len() == 5))
            .map(|d| d[1])
            .ok_or("the model gives no [1, stems, ...] output")?;
        if stems == 0 {
            return Err("the model's stem count is not fixed".into());
        }
        Ok(Model {
            seg: wave[2],
            hybrid: spec.is_some(),
            spec: spec.map_or((0, 0), |d| (d[3], d[2])),
            stems,
            plan,
        })
    }

    /// One segment (`2 * seg`, left then right) through the model: `stems` answers of `2 * seg` each.
    pub fn run(&self, segment: &[f32]) -> Result<Vec<Vec<f32>>, String> {
        let seg = self.seg;
        let wave = tract_ndarray::Array3::from_shape_vec((1, 2, seg), segment.to_vec()).map_err(e("input"))?;
        let mut inputs: TVec<TValue> = tvec!();
        let st = Stft::new(N_FFT, HOP).shifted((HOP / 2) as isize);
        if self.hybrid {
            let (frames, bins) = self.spec;
            let (re_l, im_l) = st.forward(&segment[..seg]);
            let (re_r, im_r) = st.forward(&segment[seg..]);
            let mut x = tract_ndarray::Array4::<f32>::zeros((1, 4, bins, frames));
            for t in 0..frames.min(re_l.len() / st.bins()) {
                for b in 0..bins.min(st.bins()) {
                    let k = t * st.bins() + b;
                    x[[0, 0, b, t]] = re_l[k];
                    x[[0, 1, b, t]] = im_l[k];
                    x[[0, 2, b, t]] = re_r[k];
                    x[[0, 3, b, t]] = im_r[k];
                }
            }
            // The inputs in the order the model names them: the 3-D one is the waveform.
            let model = self.plan.model();
            for o in model.input_outlets().map_err(e("inputs"))? {
                if model.outlet_fact(*o).map_err(e("input"))?.rank() == 3 {
                    inputs.push(wave.clone().into_tensor().into());
                } else {
                    inputs.push(x.clone().into_tensor().into());
                }
            }
        } else {
            inputs.push(wave.into_tensor().into());
        }
        let out = self.plan.run(inputs).map_err(e("running the model"))?;
        let mut stems = vec![vec![0.0_f32; 2 * seg]; self.stems];
        for o in &out {
            let a = o.to_plain_array_view::<f32>().map_err(e("output"))?;
            let shape = a.shape().to_vec();
            match shape.len() {
                4 if shape[1] == self.stems && shape[2] == 2 => {
                    for (s, st_out) in stems.iter_mut().enumerate() {
                        for c in 0..2 {
                            for t in 0..seg.min(shape[3]) {
                                st_out[c * seg + t] += a[[0, s, c, t]];
                            }
                        }
                    }
                }
                5 if shape[1] == self.stems && shape[2] == 4 => {
                    let (bins, frames) = (shape[3], shape[4]);
                    for (s, st_out) in stems.iter_mut().enumerate() {
                        for c in 0..2 {
                            let mut re = vec![0.0_f32; frames * st.bins()];
                            let mut im = vec![0.0_f32; frames * st.bins()];
                            for t in 0..frames {
                                for b in 0..bins.min(st.bins()) {
                                    re[t * st.bins() + b] = a[[0, s, 2 * c, b, t]];
                                    im[t * st.bins() + b] = a[[0, s, 2 * c + 1, b, t]];
                                }
                            }
                            let y = st.inverse(&re, &im, seg);
                            for (t, v) in y.iter().enumerate() {
                                st_out[c * seg + t] += v;
                            }
                        }
                    }
                }
                _ => return Err(format!("an output of the model has the shape {shape:?}, which is not known")),
            }
        }
        Ok(stems)
    }
}

/// The stems of a stereo sound at `rate`: resampled to the model's rate, split, resampled back. `progress` gets
/// 0..=1 and may return `false` to stop. Gives `model.stems` pairs of channels, as long as the input.
pub fn separate(
    model: &Model,
    left: &[f32],
    right: &[f32],
    rate: u32,
    progress: impl FnMut(f32) -> bool,
) -> Result<Vec<(Vec<f32>, Vec<f32>)>, String> {
    let n = left.len().min(right.len());
    let (l, r) = (stems::resample(&left[..n], rate, MODEL_RATE), stems::resample(&right[..n], rate, MODEL_RATE));
    // The model is trained on a sound with a level of its own: bring the mix to zero mean and unit deviation, and back.
    let mono: Vec<f32> = l.iter().zip(&r).map(|(a, b)| (a + b) * 0.5).collect();
    let mean = mono.iter().sum::<f32>() / mono.len().max(1) as f32;
    let var = mono.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / mono.len().max(1) as f32;
    let std = var.sqrt().max(1e-5);
    let norm = |x: &[f32]| x.iter().map(|v| (v - mean) / std).collect::<Vec<f32>>();
    let (ln, rn) = (norm(&l), norm(&r));
    let overlap = model.seg / 4;
    let out = stems::separate(&ln, &rn, model.seg, overlap, model.stems, |seg| model.run(seg), progress)?;
    Ok(out
        .into_iter()
        .map(|(a, b)| {
            let back = |x: Vec<f32>| -> Vec<f32> {
                let y: Vec<f32> = x.iter().map(|v| v * std + mean).collect();
                let mut y = stems::resample(&y, MODEL_RATE, rate);
                y.resize(n, 0.0);
                y
            };
            (back(a), back(b))
        })
        .collect())
}

/// Where a model file is looked for first: `models/htdemucs.onnx` in the data folder.
pub fn default_model(data: &Path) -> PathBuf {
    data.join("models").join("htdemucs.onnx")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(n: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(n)
    }

    fn tone(n: usize, f: f32, rate: f32) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * f * std::f32::consts::TAU / rate).sin() * 0.4).collect()
    }

    #[test]
    fn a_waveform_model_splits_and_the_stems_add_back() {
        let m = Model::load(&data("split.onnx")).unwrap();
        assert_eq!((m.seg, m.stems), (4096, 2));
        let (l, r) = (tone(20000, 300.0, 44100.0), tone(20000, 500.0, 44100.0));
        let out = separate(&m, &l, &r, 44100, |_| true).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].0.len(), 20000);
        for i in 100..19900 {
            assert!((out[0].0[i] + out[1].0[i] - l[i]).abs() < 2e-3, "{i}");
            assert!((out[0].1[i] * 3.0 - out[1].1[i]).abs() < 4e-3, "{i}");
        }
    }

    #[test]
    fn a_hybrid_model_goes_through_the_spectrogram_and_back() {
        let m = Model::load(&data("hybrid.onnx")).unwrap();
        assert_eq!((m.seg, m.stems, m.hybrid), (4096, 2, true));
        let (l, r) = (tone(4096, 300.0, 44100.0), tone(4096, 500.0, 44100.0));
        let mut seg = l.clone();
        seg.extend(&r);
        let out = m.run(&seg).unwrap();
        // Stem 0 = 0.5 x (time) + istft(0.5 spec) = x; stem 1 = istft(0.5 spec) = 0.5 x.
        let err0 = (600..3400).map(|i| (out[0][i] - l[i]).abs()).fold(0.0, f32::max);
        let err1 = (600..3400).map(|i| (out[1][i] - 0.5 * l[i]).abs()).fold(0.0, f32::max);
        assert!(err0 < 5e-3 && err1 < 5e-3, "{err0} {err1}");
        let err_r = (600..3400).map(|i| (out[0][4096 + i] - r[i]).abs()).fold(0.0, f32::max);
        assert!(err_r < 5e-3, "right {err_r}");
    }

    #[test]
    fn other_rates_and_a_cancel_work() {
        let m = Model::load(&data("split.onnx")).unwrap();
        let x = tone(24000, 400.0, 48000.0);
        let out = separate(&m, &x, &x, 48000, |_| true).unwrap();
        assert_eq!(out[0].0.len(), 24000);
        assert!(separate(&m, &x, &x, 48000, |_| false).is_err());
        assert!(Model::load(&data("missing.onnx")).is_err());
    }
}
