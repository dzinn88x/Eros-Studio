// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Mixer-slot effects: Eros Studio's own recreations, configured from a project's saved
//! plugin state.

pub mod balance;
pub mod chorus;
pub mod delay;
pub mod dynamics;
pub mod eq;
pub mod fast_dist;
pub mod filter;
pub mod flanger;
pub mod formula_ctrl;
pub mod limiter;
pub mod love_philter;
pub mod maximus;
pub mod peak_ctrl;
pub mod phaser;
pub mod reverb;
pub mod soft_clipper;
pub mod stereo_enhancer;
pub mod stereo_shaper;
pub mod transient_processor;
pub mod vocoder;

/// An insert effect processing interleaved stereo in place.
pub trait Effect: Send {
    fn process(&mut self, buf: &mut [f32]);
    /// Empties delay lines and filter states (a slot switched on during the song, spec: audio/mixer.md "Changes while
    /// the song plays").
    fn reset(&mut self) {}
    /// The song's tempo in BPM (effects with tempo-based times).
    fn set_tempo(&mut self, _bpm: f64) {}
    /// The delay the effect puts its output out late by, in samples (a look-ahead; spec: audio/delay-compensation.md).
    /// The engine reads it after every `process` and delays the other paths to match. Default: none.
    fn latency(&self) -> usize {
        0
    }
    /// An extra output (Fruity Stereo Shaper's difference output): the number of the track's output it goes to,
    /// counted from 1, and what the block processed last put out on it, interleaved like the block (spec:
    /// audio/sidechain.md "Extra output").
    fn extra(&self) -> Option<(usize, &[f32])> {
        None
    }
    /// A sidechain input (Fruity Limiter's): the number of the track's input it listens to, counted from 1, 0 = none
    /// (spec: audio/sidechain.md "Sidechain input").
    fn key_input(&self) -> usize {
        0
    }
    /// Processes one block with its sidechain input `key`, interleaved like the block. Called instead of `process`
    /// when `key_input` names an input and the track has one.
    fn process_keyed(&mut self, buf: &mut [f32], _key: &[f32]) {
        self.process(buf);
    }
    /// A controller's output `k` (0..1) as the block processed last left it, for the links that read it (Fruity Peak
    /// Controller's three; spec: plugins/lemon-peak-controller.md "Links"). `None`: no such output.
    fn control(&self, _k: usize) -> Option<f32> {
        None
    }
    /// The song's position and tempo for the block that follows, and the song tick it is with the ticks per beat
    /// (controllers that work on the song: Fruity Formula Controller; spec: plugins/lemon-formula-controller.md "Links").
    fn transport(&mut self, _song: &crate::instrument::TransportInfo, _tick: (u64, u16)) {}
    /// Auto-bypass when silent (spec: audio/auto-bypass.md): how long, in seconds, the effect's input and output must
    /// stay silent before its slot stops running it, its delay added; `None`: never (an effect that acts or sounds
    /// without input). Default: one second.
    fn quiet_hold(&self) -> Option<f32> {
        Some(1.0)
    }
}

/// A new slot's saved state for the effects whose state cannot be empty (an empty one makes no effect at all): their
/// settings at the factory values. `None` for a plugin that has none here.
pub fn default_state(name: &str) -> Option<Vec<u8>> {
    Some(match name {
        "Fruity Reeverb 2" => reverb::Settings::default().to_state(),
        "Fruity Delay 3" => {
            // A synced ping-pong at an eighth note (96 of 192 steps a beat), half the feedback, a moderate wet.
            let mut v = delay::DEFAULTS;
            for (k, x) in [(delay::TYPE, delay::PING_PONG), (delay::SYNC, 1), (delay::TIME, 96), (delay::FEEDBACK, 3000), (delay::WET, 3000)] {
                v[k] = x;
            }
            delay::Settings { v }.to_state()
        }
        "Fruity Soft Clipper" => soft_clipper::Settings { v: soft_clipper::DEFAULTS }.to_state(),
        "Fruity Limiter" => {
            // Version 7: the settings, the spare bank, four editor ints, the sidechain input, then the flags byte.
            let mut v = vec![7];
            v.extend_from_slice(&dynamics::DEFAULTS);
            v.extend_from_slice(&dynamics::DEFAULTS);
            v.extend_from_slice(&[0, 0, 0, 0, 0]);
            let mut state = state_of(&v);
            state.push(0);
            state
        }
        _ => return None,
    })
}

/// Creates a Eros Studio effect for a slot plugin, if one exists for that plugin.
/// The FLP plugin name only identifies the saved-state format.
pub fn from_slot(name: &str, state: &[u8], sample_rate: u32) -> Option<Box<dyn Effect>> {
    match name {
        "Fruity Parametric EQ 2" => eq::ParametricEq::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Limiter" => limiter::Limiter::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Reeverb 2" => reverb::Reverb::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Delay 3" => delay::Delay::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Soft Clipper" => soft_clipper::SoftClipper::from_state(state).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Fast Dist" => fast_dist::FastDist::from_state(state).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Balance" => balance::Balance::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Stereo Enhancer" => stereo_enhancer::StereoEnhancer::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Chorus" => chorus::Chorus::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Flanger" => flanger::Flanger::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Phaser" => phaser::Phaser::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Stereo Shaper" => stereo_shaper::StereoShaper::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Love Philter" => love_philter::LovePhilter::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Maximus" => maximus::Maximus::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Transient Processor" => {
            transient_processor::TransientProcessor::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>)
        }
        "Fruity Filter" => filter::Filter::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Peak Controller" => peak_ctrl::PeakController::from_state(state).map(|e| Box::new(e) as Box<dyn Effect>),
        "Fruity Formula Controller" => {
            formula_ctrl::FormulaController::from_state(state).map(|e| Box::new(e) as Box<dyn Effect>)
        }
        "Vocodex" => vocoder::VocoderFx::from_state(state, sample_rate).map(|e| Box::new(e) as Box<dyn Effect>),
        _ => None,
    }
}

/// Little-endian int32 field `k` of a saved state.
pub(crate) fn field(state: &[u8], k: usize) -> Option<i32> {
    state.get(4 * k..4 * k + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()))
}

/// `N` little-endian int32 fields of a saved state from field `first` on; `None` when the state is shorter.
pub(crate) fn ints<const N: usize>(state: &[u8], first: usize) -> Option<[i32; N]> {
    let mut v = [0; N];
    for (k, x) in v.iter_mut().enumerate() {
        *x = field(state, first + k)?;
    }
    Some(v)
}

/// Values as a saved state of little-endian int32 fields.
pub(crate) fn state_of(v: &[i32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}


#[cfg(test)]
mod default_state_tests {
    use super::*;

    /// One second of a decaying 200 Hz burst at 44.1 kHz, interleaved stereo, then silence.
    fn burst(secs: f32) -> Vec<f32> {
        (0..(44100.0 * secs) as usize * 2).map(|i| if i / 2 < 4000 { 0.5 * (i as f32 / 2.0 * 0.0285).sin() * (1.0 - (i / 2) as f32 / 4000.0) } else { 0.0 }).collect()
    }

    #[test]
    fn every_effect_with_a_default_state_plays_from_it() {
        for name in ["Fruity Reeverb 2", "Fruity Delay 3", "Fruity Soft Clipper", "Fruity Limiter"] {
            let state = default_state(name).unwrap_or_else(|| panic!("{name} has no default state"));
            assert!(from_slot(name, &state, 44100).is_some(), "{name}: the engine does not take its default state");
            assert!(from_slot(name, &[], 44100).is_none(), "{name}: an empty state makes no effect");
        }
        assert!(default_state("Fruity Balance").is_none());
    }

    #[test]
    fn the_reverb_and_the_delay_leave_a_tail_from_their_default_state() {
        for name in ["Fruity Reeverb 2", "Fruity Delay 3"] {
            let mut fx = from_slot(name, &default_state(name).unwrap(), 44100).unwrap();
            let mut x = burst(2.0);
            fx.process(&mut x);
            // Between 0.2 s and 0.5 s only the effect sounds: the burst itself ended at 0.09 s.
            let tail: f32 = x[2 * 8820..2 * 22050].iter().map(|v| v * v).sum();
            assert!(tail > 0.5, "{name}: nothing is left after the burst ({tail})");
            assert!(x.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn the_limiter_and_the_clipper_keep_a_loud_signal_in_bounds() {
        for name in ["Fruity Limiter", "Fruity Soft Clipper"] {
            let mut fx = from_slot(name, &default_state(name).unwrap(), 44100).unwrap();
            let mut x: Vec<f32> = (0..88200).map(|i| 3.0 * (i as f32 * 0.02).sin()).collect();
            for block in x.chunks_mut(512) {
                fx.process(block);
            }
            let peak = x[44100..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(peak < 1.6 && peak > 0.05, "{name}: peak {peak}");
        }
    }
}
