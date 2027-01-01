// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Craft's "Listen": the idea is rendered offline with the same engines the channels will use (Eros Synth, Eros
//! Bass, Eros Drum sounds), written to a WAV file in the temporary folder and played once on the previews' stream.
//! Nothing is added to the project. The mixer effects are not part of it.

use os_craft::{Idea, Layer};
use os_dsp::{bass, drumsynth, lego};

pub const RATE: u32 = 44_100;
const BLOCK: usize = 256;
/// Seconds of tail after the last note (reverb-less, but releases and 808 tails need room).
const TAIL: f32 = 1.5;

/// The idea as stereo audio at `RATE`: `chords` and `melody` are Eros Synth graphs, `bass_patch` an Eros Bass patch.
pub fn render(idea: &Idea, chords: &lego::Graph, melody: &lego::Graph, bass_patch: &bass::Patch) -> (Vec<f32>, Vec<f32>) {
    let rate = RATE as f32;
    let frames_per_tick = f64::from(RATE) * 60.0 / (f64::from(idea.bpm.max(1.0)) * f64::from(os_craft::TPB));
    // (frame, on, layer, key, velocity): offs first at the same frame so a repeated key restarts.
    let mut events: Vec<(usize, bool, Layer, u8, u8)> = Vec::new();
    let mut end = 0usize;
    for layer in Layer::ALL {
        for n in idea.notes(layer) {
            let on = (f64::from(n.start) * frames_per_tick) as usize;
            let off = (f64::from(n.start + n.len) * frames_per_tick) as usize;
            events.push((on, true, layer, n.key, n.vel));
            if layer != Layer::Drums {
                events.push((off, false, layer, n.key, 0));
            }
            end = end.max(off);
        }
    }
    events.sort_by_key(|e| (e.0, e.1, e.2 as u8));
    let total = end + (TAIL * rate) as usize;
    let (mut left, mut right) = (vec![0.0f32; total], vec![0.0f32; total]);

    let mut synths = [lego::Lego::new(rate), lego::Lego::new(rate)];
    synths[0].set_graph(chords);
    synths[1].set_graph(melody);
    let mut bass_voice = bass::Bass::new(rate);
    bass_voice.patch = bass_patch.clone();
    let mut drums = drumsynth::DrumSynth::new(rate);
    *drums.kit_mut() = drumsynth::DrumKit::factory();
    let gains = [0.45f32, 0.4, 0.7, 0.7];

    let (mut at, mut next) = (0usize, 0usize);
    let (mut bl, mut br) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    while at < total {
        let len = BLOCK.min(total - at);
        // The events of this block are started at its beginning (at most 256 frames, 6 ms, early).
        while next < events.len() && events[next].0 < at + len {
            let (_, on, layer, key, vel) = events[next];
            let v = f32::from(vel) / 127.0;
            match (layer, on) {
                (Layer::Chords, true) => synths[0].note_on(key, v),
                (Layer::Chords, false) => synths[0].note_off(key),
                (Layer::Melody, true) => synths[1].note_on(key, v),
                (Layer::Melody, false) => synths[1].note_off(key),
                (Layer::Bass, true) => bass_voice.note_on(key, v),
                (Layer::Bass, false) => bass_voice.note_off(key),
                (Layer::Drums, true) => drums.note_on(key, v),
                (Layer::Drums, false) => {}
            }
            next += 1;
        }
        let mix = |out: &mut [f32], from: &[f32], g: f32| out.iter_mut().zip(from).for_each(|(o, x)| *o += x * g);
        for (i, s) in synths.iter_mut().enumerate() {
            bl[..len].fill(0.0);
            br[..len].fill(0.0);
            s.render(&mut bl[..len], &mut br[..len]);
            mix(&mut left[at..at + len], &bl[..len], gains[i]);
            mix(&mut right[at..at + len], &br[..len], gains[i]);
        }
        bl[..len].fill(0.0);
        br[..len].fill(0.0);
        bass_voice.render(&mut bl[..len], &mut br[..len]);
        mix(&mut left[at..at + len], &bl[..len], gains[2]);
        mix(&mut right[at..at + len], &br[..len], gains[2]);
        bl[..len].fill(0.0);
        br[..len].fill(0.0);
        drums.render(&mut [&mut bl[..len], &mut br[..len]]);
        mix(&mut left[at..at + len], &bl[..len], gains[3]);
        mix(&mut right[at..at + len], &br[..len], gains[3]);
        at += len;
    }
    // A soft ceiling instead of a hard clip.
    for x in left.iter_mut().chain(right.iter_mut()) {
        *x = x.tanh();
    }
    (left, right)
}

/// A 16-bit stereo WAV file.
pub fn wav(left: &[f32], right: &[f32]) -> Vec<u8> {
    let data = left.len() as u32 * 4;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend(b"RIFF");
    w.extend((36 + data).to_le_bytes());
    w.extend(b"WAVEfmt ");
    for v in [16u32, 0x0002_0001, RATE, RATE * 4, 0x0010_0004] {
        w.extend(v.to_le_bytes());
    }
    w.extend(b"data");
    w.extend(data.to_le_bytes());
    for (l, r) in left.iter().zip(right) {
        for x in [l, r] {
            w.extend(((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_craft::{Genre, Settings};

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    #[test]
    fn an_idea_renders_to_sound_of_the_right_length() {
        let idea = Idea::generate(Settings { genre: Genre::TrapDrill, bars: 4, ..Settings::default() });
        let (synth, bass) = (lego::factory(), bass::factory());
        let (l, r) = render(&idea, &synth[0], &synth[1], &bass[0]);
        let secs = l.len() as f32 / RATE as f32;
        let expect = 4.0 * 4.0 * 60.0 / idea.bpm + TAIL;
        assert!((secs - expect).abs() < 0.6, "{secs} s, expected about {expect} s");
        assert_eq!(l.len(), r.len());
        assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() <= 1.0));
        assert!(rms(&l) > 0.01, "rms {}", rms(&l));
        // Each half bar has something in it: the idea is not silent in the second half.
        let half = l.len() / 2;
        assert!(rms(&l[half..]) > 0.005);
    }

    #[test]
    fn the_wav_has_a_correct_header() {
        let w = wav(&[0.0, 0.5, -0.5], &[0.0, 0.25, -0.25]);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + 12);
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize, w.len() - 8);
        assert_eq!(i16::from_le_bytes([w[48], w[49]]), 16383);
    }
}
