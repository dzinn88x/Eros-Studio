// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Synth: Eros Studio's synthesizer instrument as a VST3 / CLAP plugin (nice-plug). The sound is
//! `os_dsp::synth`; this crate is the parameters, the MIDI and the glue. Every control is a host-visible parameter (the
//! host's own parameter view edits them; there is no editor of its own yet), and a preset is a set of parameter values
//! (`patch_params`).

#[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
pub mod editor;

use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::midi::Key;
use nice_plug::prelude::*;
use os_dsp::synth::{Adsr, Filter, LfoDest, LfoShape, Noise, Patch, Synth, Wave, UNISON_MAX};

/// The synth's name as the host shows it.
pub const NAME_SHOWN: &str = "Eros Synth";

fn pct(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0)))
}

fn semis(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: -24.0, max: 24.0 }).with_step_size(1.0).with_unit(" st")
}

fn cents(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: -100.0, max: 100.0 }).with_unit(" ct")
}

fn secs(name: &str, default: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Skewed { min: 0.0, max, factor: FloatRange::skew_factor(-2.0) }).with_unit(" s").with_value_to_string(Arc::new(|v| format!("{v:.2}")))
}

#[derive(Params)]
pub struct SynthParams {
    #[id = "wave1"]
    pub wave1: EnumParam<WaveP>,
    #[id = "level1"]
    pub level1: FloatParam,
    #[id = "semi1"]
    pub semi1: FloatParam,
    #[id = "cents1"]
    pub cents1: FloatParam,
    #[id = "pw"]
    pub pulse_width: FloatParam,
    #[id = "unison"]
    pub unison: IntParam,
    #[id = "detune"]
    pub detune: FloatParam,
    #[id = "spread"]
    pub spread: FloatParam,
    #[id = "wave2"]
    pub wave2: EnumParam<WaveP>,
    #[id = "level2"]
    pub level2: FloatParam,
    #[id = "semi2"]
    pub semi2: FloatParam,
    #[id = "cents2"]
    pub cents2: FloatParam,
    #[id = "fm"]
    pub fm: FloatParam,
    #[id = "noise"]
    pub noise: EnumParam<NoiseP>,
    #[id = "noiselvl"]
    pub noise_level: FloatParam,
    #[id = "filter"]
    pub filter: EnumParam<FilterP>,
    #[id = "cutoff"]
    pub cutoff: FloatParam,
    #[id = "reso"]
    pub resonance: FloatParam,
    #[id = "fenvamt"]
    pub env_amount: FloatParam,
    #[id = "keytrk"]
    pub key_track: FloatParam,
    #[id = "vowel"]
    pub vowel: IntParam,
    #[id = "aa"]
    pub amp_a: FloatParam,
    #[id = "ad"]
    pub amp_d: FloatParam,
    #[id = "as"]
    pub amp_s: FloatParam,
    #[id = "ar"]
    pub amp_r: FloatParam,
    #[id = "fa"]
    pub fenv_a: FloatParam,
    #[id = "fd"]
    pub fenv_d: FloatParam,
    #[id = "fs"]
    pub fenv_s: FloatParam,
    #[id = "fr"]
    pub fenv_r: FloatParam,
    #[id = "lfoshp"]
    pub lfo_shape: EnumParam<LfoShapeP>,
    #[id = "lforate"]
    pub lfo_rate: FloatParam,
    #[id = "lfodpt"]
    pub lfo_depth: FloatParam,
    #[id = "lfodst"]
    pub lfo_dest: EnumParam<LfoDestP>,
    #[id = "glide"]
    pub glide: FloatParam,
    #[id = "gain"]
    pub gain: FloatParam,
    /// The harmonic list of the additive wave, as `Patch::harmonics` text (sixteen numbers).
    #[persist = "harmonics"]
    pub harmonics: Arc<std::sync::RwLock<String>>,
}

macro_rules! param_enum {
    ($name:ident, $target:ty, $($v:ident => $t:path),+ $(,)?) => {
        #[derive(Enum, PartialEq, Clone, Copy)]
        pub enum $name {
            $($v),+
        }
        impl $name {
            fn to_dsp(self) -> $target {
                match self { $($name::$v => $t),+ }
            }
            fn of_dsp(v: $target) -> $name {
                match v { $($t => $name::$v),+ }
            }
        }
    };
}
param_enum!(WaveP, Wave, Sine => Wave::Sine, Triangle => Wave::Triangle, Saw => Wave::Saw, Pulse => Wave::Pulse, Additive => Wave::Additive);
param_enum!(NoiseP, Noise, Off => Noise::Off, White => Noise::White, Pink => Noise::Pink, Crushed => Noise::Crushed);
param_enum!(
    FilterP, Filter, Lp12 => Filter::Lp12, Lp24 => Filter::Lp24, Hp12 => Filter::Hp12, Hp24 => Filter::Hp24, Band => Filter::Band,
    Notch => Filter::Notch, Comb => Filter::Comb, Formant => Filter::Formant
);
param_enum!(LfoShapeP, LfoShape, Sine => LfoShape::Sine, Triangle => LfoShape::Triangle, Saw => LfoShape::Saw, Square => LfoShape::Square, Random => LfoShape::Random);
param_enum!(LfoDestP, LfoDest, Pitch => LfoDest::Pitch, Cutoff => LfoDest::Cutoff, Amp => LfoDest::Amp, PulseWidth => LfoDest::PulseWidth);

impl Default for SynthParams {
    fn default() -> SynthParams {
        let d = Patch::default();
        let hz = |name: &str, default: f32| {
            FloatParam::new(name, default, FloatRange::Skewed { min: 20.0, max: 20000.0, factor: FloatRange::skew_factor(-2.5) }).with_unit(" Hz")
        };
        SynthParams {
            wave1: EnumParam::new("Osc 1 wave", WaveP::of_dsp(d.wave1)),
            level1: pct("Osc 1 level", d.level1),
            semi1: semis("Osc 1 semitones", d.semi1),
            cents1: cents("Osc 1 cents", d.cents1),
            pulse_width: FloatParam::new("Pulse width", d.pulse_width, FloatRange::Linear { min: 0.05, max: 0.95 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0))),
            unison: IntParam::new("Unison voices", d.unison as i32, IntRange::Linear { min: 1, max: UNISON_MAX as i32 }),
            detune: FloatParam::new("Unison detune", d.detune, FloatRange::Linear { min: 0.0, max: 100.0 }).with_unit(" ct").with_value_to_string(Arc::new(|v| format!("{v:.0}"))),
            spread: pct("Unison spread", d.spread),
            wave2: EnumParam::new("Osc 2 wave", WaveP::of_dsp(d.wave2)),
            level2: pct("Osc 2 level", d.level2),
            semi2: semis("Osc 2 semitones", d.semi2),
            cents2: cents("Osc 2 cents", d.cents2),
            fm: FloatParam::new("FM amount", d.fm, FloatRange::Linear { min: 0.0, max: 4.0 }).with_value_to_string(Arc::new(|v| format!("{v:.2}"))),
            noise: EnumParam::new("Noise", NoiseP::of_dsp(d.noise)),
            noise_level: pct("Noise level", d.noise_level),
            filter: EnumParam::new("Filter", FilterP::of_dsp(d.filter)),
            cutoff: hz("Cutoff", d.cutoff),
            resonance: pct("Resonance", d.resonance),
            env_amount: FloatParam::new("Filter envelope amount", d.env_amount, FloatRange::Linear { min: -6.0, max: 6.0 }).with_unit(" oct").with_value_to_string(Arc::new(|v| format!("{v:.1}"))),
            key_track: FloatParam::new("Filter key tracking", d.key_track, FloatRange::Linear { min: 0.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{v:.2}"))),
            vowel: IntParam::new("Vowel (A E I O U)", d.vowel as i32, IntRange::Linear { min: 0, max: 4 })
                .with_value_to_string(Arc::new(|v| ["A", "E", "I", "O", "U"][v.clamp(0, 4) as usize].to_string())),
            amp_a: secs("Amp attack", d.amp.attack, 8.0),
            amp_d: secs("Amp decay", d.amp.decay, 8.0),
            amp_s: pct("Amp sustain", d.amp.sustain),
            amp_r: secs("Amp release", d.amp.release, 10.0),
            fenv_a: secs("Filter attack", d.fenv.attack, 8.0),
            fenv_d: secs("Filter decay", d.fenv.decay, 8.0),
            fenv_s: pct("Filter sustain", d.fenv.sustain),
            fenv_r: secs("Filter release", d.fenv.release, 10.0),
            lfo_shape: EnumParam::new("LFO shape", LfoShapeP::of_dsp(d.lfo_shape)),
            lfo_rate: FloatParam::new("LFO rate", d.lfo_rate, FloatRange::Skewed { min: 0.05, max: 30.0, factor: FloatRange::skew_factor(-1.5) }).with_unit(" Hz").with_value_to_string(Arc::new(|v| format!("{v:.2}"))),
            lfo_depth: pct("LFO depth", d.lfo_depth),
            lfo_dest: EnumParam::new("LFO destination", LfoDestP::of_dsp(d.lfo_dest)),
            glide: secs("Glide", d.glide, 2.0),
            gain: pct("Master gain", d.gain),
            harmonics: Arc::new(std::sync::RwLock::new(String::new())),
        }
    }
}

impl SynthParams {
    /// Writes the patch the parameters stand for into `p` (nothing is allocated: the name stays as it is).
    pub fn fill(&self, p: &mut Patch) {
        p.wave1 = self.wave1.value().to_dsp();
        p.level1 = self.level1.value();
        p.semi1 = self.semi1.value();
        p.cents1 = self.cents1.value();
        p.pulse_width = self.pulse_width.value();
        p.unison = self.unison.value().clamp(1, UNISON_MAX as i32) as usize;
        p.detune = self.detune.value();
        p.spread = self.spread.value();
        p.wave2 = self.wave2.value().to_dsp();
        p.level2 = self.level2.value();
        p.semi2 = self.semi2.value();
        p.cents2 = self.cents2.value();
        p.fm = self.fm.value();
        p.noise = self.noise.value().to_dsp();
        p.noise_level = self.noise_level.value();
        p.filter = self.filter.value().to_dsp();
        p.cutoff = self.cutoff.value();
        p.resonance = self.resonance.value();
        p.env_amount = self.env_amount.value();
        p.key_track = self.key_track.value();
        p.vowel = self.vowel.value().clamp(0, 4) as usize;
        p.amp = Adsr { attack: self.amp_a.value(), decay: self.amp_d.value(), sustain: self.amp_s.value(), release: self.amp_r.value() };
        p.fenv = Adsr { attack: self.fenv_a.value(), decay: self.fenv_d.value(), sustain: self.fenv_s.value(), release: self.fenv_r.value() };
        p.lfo_shape = self.lfo_shape.value().to_dsp();
        p.lfo_rate = self.lfo_rate.value();
        p.lfo_depth = self.lfo_depth.value();
        p.lfo_dest = self.lfo_dest.value().to_dsp();
        p.glide = self.glide.value();
        p.gain = self.gain.value();
    }

    /// The additive wave's harmonic list (saved with the project), read when the plugin starts.
    pub fn read_harmonics(&self, p: &mut Patch) {
        if let Ok(h) = self.harmonics.read() {
            let v: Vec<f32> = h.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if !v.is_empty() {
                p.harmonics = [0.0; os_dsp::synth::HARMONICS];
                for (d, s) in p.harmonics.iter_mut().zip(v) {
                    *d = s;
                }
            }
        }
    }
}

/// The parameter values (by parameter name) that make `p`, for a host that sets parameters by name (the presets menu):
/// a decimal parameter is given in the host's 0..1 range, a choice or a whole number as its index (a whole number counts from its lowest value).
pub fn patch_params(p: &Patch) -> Vec<(&'static str, f32)> {
    let wave = |w: Wave| WaveP::of_dsp(w) as usize as f32;
    let sp = SynthParams::default();
    let n = |param: &FloatParam, v: f32| param.preview_normalized(v);
    vec![
        ("Osc 1 wave", wave(p.wave1)),

        ("Osc 1 level", n(&sp.level1, p.level1)),
        ("Osc 1 semitones", n(&sp.semi1, p.semi1)),
        ("Osc 1 cents", n(&sp.cents1, p.cents1)),
        ("Pulse width", n(&sp.pulse_width, p.pulse_width)),
        ("Unison voices", p.unison.saturating_sub(1) as f32),

        ("Unison detune", n(&sp.detune, p.detune)),
        ("Unison spread", n(&sp.spread, p.spread)),
        ("Osc 2 wave", wave(p.wave2)),

        ("Osc 2 level", n(&sp.level2, p.level2)),
        ("Osc 2 semitones", n(&sp.semi2, p.semi2)),
        ("Osc 2 cents", n(&sp.cents2, p.cents2)),
        ("FM amount", n(&sp.fm, p.fm)),
        ("Noise", NoiseP::of_dsp(p.noise) as usize as f32),

        ("Noise level", n(&sp.noise_level, p.noise_level)),
        ("Filter", FilterP::of_dsp(p.filter) as usize as f32),

        ("Cutoff", n(&sp.cutoff, p.cutoff)),
        ("Resonance", n(&sp.resonance, p.resonance)),
        ("Filter envelope amount", n(&sp.env_amount, p.env_amount)),
        ("Filter key tracking", n(&sp.key_track, p.key_track)),
        ("Vowel (A E I O U)", p.vowel as f32),

        ("Amp attack", n(&sp.amp_a, p.amp.attack)),
        ("Amp decay", n(&sp.amp_d, p.amp.decay)),
        ("Amp sustain", n(&sp.amp_s, p.amp.sustain)),
        ("Amp release", n(&sp.amp_r, p.amp.release)),
        ("Filter attack", n(&sp.fenv_a, p.fenv.attack)),
        ("Filter decay", n(&sp.fenv_d, p.fenv.decay)),
        ("Filter sustain", n(&sp.fenv_s, p.fenv.sustain)),
        ("Filter release", n(&sp.fenv_r, p.fenv.release)),
        ("LFO shape", LfoShapeP::of_dsp(p.lfo_shape) as usize as f32),

        ("LFO rate", n(&sp.lfo_rate, p.lfo_rate)),
        ("LFO depth", n(&sp.lfo_depth, p.lfo_depth)),
        ("LFO destination", LfoDestP::of_dsp(p.lfo_dest) as usize as f32),

        ("Glide", n(&sp.glide, p.glide)),
        ("Master gain", n(&sp.gain, p.gain)),
    ]
}

pub struct ErosSynth {
    params: Arc<SynthParams>,
    synth: Synth,
    bend: f32,
}

impl Default for ErosSynth {
    fn default() -> ErosSynth {
        ErosSynth { params: Arc::new(SynthParams::default()), synth: Synth::new(44100.0), bend: 0.0 }
    }
}

impl ErosSynth {
    fn event(&mut self, ev: NoteEvent<()>) {
        match ev {
            NoteEvent::NoteOn { key: Key::Number(note), velocity, .. } => self.synth.note_on(note, velocity),
            NoteEvent::NoteOff { key: Key::Number(note), .. } => self.synth.note_off(note),
            NoteEvent::MidiPitchBend { value, .. } => self.bend = (value * 2.0 - 1.0) * 2.0,
            NoteEvent::MidiCC { cc: 120 | 123, .. } => self.synth.all_off(),
            _ => {}
        }
    }
}

impl Plugin for ErosSynth {
    const NAME: &'static str = NAME_SHOWN;
    const VENDOR: &'static str = "Eros Studio";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];
    const MIDI_INPUT: MidiConfig = MidiConfig::MidiCCs;
    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    #[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
    type Editor = editor::SynthEditor;
    #[cfg(not(all(feature = "editor", any(target_os = "linux", target_os = "macos"))))]
    type Editor = ();
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    #[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        Some(editor::SynthEditor::new(self.params.clone()))
    }

    fn activate(&mut self, _layout: &AudioIOLayout, config: &BufferConfig, _ctx: &mut impl ActivateContext<Self>) -> bool {
        self.synth.set_rate(config.sample_rate);
        self.params.read_harmonics(&mut self.synth.patch);
        true
    }

    fn reset(&mut self) {
        self.synth.all_off();
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let len = buffer.samples();
        let out = buffer.as_slice();
        for ch in out.iter_mut() {
            ch.fill(0.0);
        }
        // The pitch wheel (±2 semitones) moves oscillator 1 for the block.
        let params = self.params.clone();
        params.fill(&mut self.synth.patch);
        self.synth.patch.semi1 += self.bend;
        let mut at = 0;
        while let Some(ev) = ctx.next_event() {
            let t = (ev.timing() as usize).min(len);
            if t > at {
                let (left, right) = out.split_at_mut(1);
                self.synth.render(&mut left[0][at..t], &mut right[0][at..t]);
                at = t;
            }
            self.event(ev);
        }
        if at < len {
            let (left, right) = out.split_at_mut(1);
            self.synth.render(&mut left[0][at..len], &mut right[0][at..len]);
        }
        if self.synth.active_voices() > 0 { ProcessStatus::KeepAlive } else { ProcessStatus::Normal }
    }
}

impl ClapPlugin for ErosSynth {
    const CLAP_ID: &'static str = "org.erosstudio.eros-synth";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Eros Studio's synthesizer instrument");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Instrument, ClapFeature::Synthesizer, ClapFeature::Stereo];
}

impl Vst3Plugin for ErosSynth {
    const VST3_CLASS_ID: [u8; 16] = *b"ErosStudioSynth0";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Synth];
}

#[cfg(not(feature = "linked"))]
nice_export_clap!(ErosSynth);
#[cfg(not(feature = "linked"))]
nice_export_vst3!(ErosSynth);
os_plugkit::linked_clap_entry!(ErosSynth);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_make_the_init_patch() {
        let p = SynthParams::default();
        let mut got = Patch::default();
        p.fill(&mut got);
        assert_eq!(got, Patch::default());
    }

    #[test]
    fn every_patch_value_names_a_parameter() {
        let p = SynthParams::default();
        let names: Vec<String> = p.param_map().iter().map(|(_, ptr, _)| unsafe { ptr.name().to_string() }).collect();
        for (n, _) in patch_params(&Patch::default()) {
            assert!(names.iter().any(|x| x == n), "{n}");
        }
        assert_eq!(patch_params(&Patch::default()).len(), names.len(), "every parameter has a value in a patch");
    }

    #[test]
    fn the_name_is_unchanged_by_filling() {
        let p = SynthParams::default();
        let mut x = Patch::named("Mine".into());
        p.fill(&mut x);
        assert_eq!(x.name, "Mine");
    }
}
