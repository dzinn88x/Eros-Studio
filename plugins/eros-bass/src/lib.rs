// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Bass: Eros Studio's bass instrument (808, bass and log drum) as a VST3 / CLAP plugin (nice-plug). The sound is
//! `os_dsp::bass`; this crate is the parameters, the MIDI and the glue. Every control is a host-visible parameter, and a
//! preset is a set of parameter values (`patch_params`).

#[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
pub mod editor;

use std::num::NonZeroU32;
use std::sync::Arc;

use nice_plug::midi::Key;
use nice_plug::prelude::*;
use os_dsp::bass::{Bass, Drive, Filter, GlideCurve, GlideMode, Mode, Patch, Ratio, Shape, UNISON_MAX};

/// The instrument's name as the host shows it.
pub const NAME_SHOWN: &str = "Eros Bass";

fn pct(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0)))
}

fn semis(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: -24.0, max: 24.0 }).with_step_size(1.0).with_unit(" st")
}

fn secs(name: &str, default: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Skewed { min: 0.0, max, factor: FloatRange::skew_factor(-2.0) })
        .with_unit(" s")
        .with_value_to_string(Arc::new(|v| format!("{v:.2}")))
}

macro_rules! param_enum {
    ($name:ident, $target:ty, $($(#[$a:meta])* $v:ident => $t:path),+ $(,)?) => {
        #[derive(Enum, PartialEq, Clone, Copy)]
        pub enum $name {
            $($(#[$a])* $v),+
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
param_enum!(ModeP, Mode, #[name = "808"] Eng808 => Mode::Eng808, #[name = "Bass"] Bass => Mode::Bass, #[name = "Log drum"] LogDrum => Mode::LogDrum);
param_enum!(ShapeP, Shape, Saw => Shape::Saw, Square => Shape::Square, Triangle => Shape::Triangle, Sine => Shape::Sine);
param_enum!(FilterP, Filter, #[name = "Ladder 24"] Ladder24 => Filter::Ladder24, #[name = "Acid 303"] Acid303 => Filter::Acid303);
param_enum!(DriveP, Drive, Tube => Drive::Tube, Tape => Drive::Tape, Overdrive => Drive::Overdrive);
param_enum!(GlideModeP, GlideMode, Legato => GlideMode::Legato, Always => GlideMode::Always);
param_enum!(GlideCurveP, GlideCurve, Linear => GlideCurve::Linear, #[name = "Exp"] Exponential => GlideCurve::Exponential);
param_enum!(RatioP, Ratio, #[name = "2:1"] Two => Ratio::Two, #[name = "3:1"] Three => Ratio::Three, #[name = "4:1"] Four => Ratio::Four);

#[derive(Params)]
pub struct BassParams {
    #[id = "gain"]
    pub gain: FloatParam,
    #[id = "glide"]
    pub glide: FloatParam,
    #[id = "xover"]
    pub xover: FloatParam,
    #[id = "drive"]
    pub drive: FloatParam,
    #[id = "aa"]
    pub amp_a: FloatParam,
    #[id = "ad"]
    pub amp_d: FloatParam,
    #[id = "ar"]
    pub amp_r: FloatParam,
    #[id = "as"]
    pub amp_s: FloatParam,
    #[id = "pitch"]
    pub pitch: FloatParam,
    #[id = "pdecay"]
    pub pdecay: FloatParam,
    #[id = "pcurve"]
    pub pcurve: FloatParam,
    #[id = "tone"]
    pub tone: FloatParam,
    #[id = "sub2"]
    pub sub2: FloatParam,
    #[id = "sub3"]
    pub sub3: FloatParam,
    #[id = "click"]
    pub click: FloatParam,
    #[id = "clicktone"]
    pub click_tone: FloatParam,
    #[id = "level2"]
    pub level2: FloatParam,
    #[id = "semi2"]
    pub semi2: FloatParam,
    #[id = "detune2"]
    pub detune2: FloatParam,
    #[id = "pw"]
    pub pw: FloatParam,
    #[id = "unidet"]
    pub unison_detune: FloatParam,
    #[id = "spread"]
    pub spread: FloatParam,
    #[id = "sublvl"]
    pub sub_level: FloatParam,
    #[id = "cutoff"]
    pub cutoff: FloatParam,
    #[id = "reso"]
    pub resonance: FloatParam,
    #[id = "fenvamt"]
    pub env_amount: FloatParam,
    #[id = "keytrk"]
    pub key_track: FloatParam,
    #[id = "fa"]
    pub fenv_a: FloatParam,
    #[id = "fd"]
    pub fenv_d: FloatParam,
    #[id = "fr"]
    pub fenv_r: FloatParam,
    #[id = "fs"]
    pub fenv_s: FloatParam,
    #[id = "knock"]
    pub knock: FloatParam,
    #[id = "kdecay"]
    pub knock_decay: FloatParam,
    #[id = "weight"]
    pub weight: FloatParam,
    #[id = "body"]
    pub body: FloatParam,
    #[id = "mode"]
    pub mode: EnumParam<ModeP>,
    #[id = "glidemode"]
    pub glide_mode: EnumParam<GlideModeP>,
    #[id = "glidecurve"]
    pub glide_curve: EnumParam<GlideCurveP>,
    #[id = "drivetype"]
    pub drive_type: EnumParam<DriveP>,
    #[id = "shape1"]
    pub shape1: EnumParam<ShapeP>,
    #[id = "shape2"]
    pub shape2: EnumParam<ShapeP>,
    #[id = "filter"]
    pub filter: EnumParam<FilterP>,
    #[id = "ratio"]
    pub ratio: EnumParam<RatioP>,
    #[id = "unison"]
    pub unison: IntParam,
}

impl Default for BassParams {
    fn default() -> BassParams {
        let d = Patch::default();
        BassParams {
            gain: pct("Master gain", d.gain),
            glide: secs("Glide", d.glide, 2.0),
            xover: FloatParam::new("Sub crossover", d.crossover, FloatRange::Linear { min: 80.0, max: 180.0 }).with_unit(" Hz").with_value_to_string(Arc::new(|v| format!("{v:.0}"))),
            drive: pct("Drive", d.drive),
            amp_a: secs("Amp attack", d.amp.attack, 8.0),
            amp_d: secs("Amp decay", d.amp.decay, 8.0),
            amp_r: secs("Amp release", d.amp.release, 10.0),
            amp_s: pct("Amp sustain", d.amp.sustain),
            pitch: FloatParam::new("Pitch drop", d.pitch_amount, FloatRange::Linear { min: 0.0, max: 48.0 }).with_unit(" st").with_value_to_string(Arc::new(|v| format!("{v:.1}"))),
            pdecay: FloatParam::new("Pitch decay", d.pitch_decay, FloatRange::Skewed { min: 0.005, max: 0.8, factor: FloatRange::skew_factor(-2.0) }).with_unit(" s").with_value_to_string(Arc::new(|v| format!("{v:.3}"))),
            pcurve: pct("Pitch curve", d.pitch_curve),
            tone: pct("Tone", d.tone),
            sub2: pct("2nd harmonic", d.sub2),
            sub3: pct("3rd harmonic", d.sub3),
            click: pct("Click", d.click),
            click_tone: FloatParam::new("Click tone", d.click_tone, FloatRange::Skewed { min: 200.0, max: 12000.0, factor: FloatRange::skew_factor(-2.0) }).with_unit(" Hz").with_value_to_string(Arc::new(|v| format!("{v:.0}"))),
            level2: pct("Osc 2 level", d.level2),
            semi2: semis("Osc 2 semitones", d.semi2),
            detune2: FloatParam::new("Osc 2 detune", d.detune2, FloatRange::Linear { min: -50.0, max: 50.0 }).with_unit(" ct").with_value_to_string(Arc::new(|v| format!("{v:.0}"))),
            pw: FloatParam::new("Pulse width", d.pulse_width, FloatRange::Linear { min: 0.05, max: 0.95 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0))),
            unison_detune: FloatParam::new("Unison detune", d.unison_detune, FloatRange::Linear { min: 0.0, max: 100.0 }).with_unit(" ct").with_value_to_string(Arc::new(|v| format!("{v:.0}"))),
            spread: pct("Unison spread", d.spread),
            sub_level: pct("Sub level", d.sub_level),
            cutoff: FloatParam::new("Cutoff", d.cutoff, FloatRange::Skewed { min: 20.0, max: 20000.0, factor: FloatRange::skew_factor(-2.5) }).with_unit(" Hz").with_value_to_string(Arc::new(|v| format!("{v:.0}"))),
            resonance: pct("Resonance", d.resonance),
            env_amount: FloatParam::new("Filter envelope amount", d.env_amount, FloatRange::Linear { min: -6.0, max: 6.0 }).with_unit(" oct").with_value_to_string(Arc::new(|v| format!("{v:.1}"))),
            key_track: FloatParam::new("Filter key tracking", d.key_track, FloatRange::Linear { min: 0.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{v:.2}"))),
            fenv_a: secs("Filter attack", d.fenv.attack, 8.0),
            fenv_d: secs("Filter decay", d.fenv.decay, 8.0),
            fenv_r: secs("Filter release", d.fenv.release, 10.0),
            fenv_s: pct("Filter sustain", d.fenv.sustain),
            knock: pct("Wood knock", d.knock),
            knock_decay: secs("Knock decay", d.knock_decay, 0.5),
            weight: pct("Sub weight", d.weight),
            body: pct("Body resonance", d.body),
            mode: EnumParam::new("Mode", ModeP::of_dsp(d.mode)),
            glide_mode: EnumParam::new("Glide mode", GlideModeP::of_dsp(d.glide_mode)),
            glide_curve: EnumParam::new("Glide curve", GlideCurveP::of_dsp(d.glide_curve)),
            drive_type: EnumParam::new("Drive type", DriveP::of_dsp(d.drive_type)),
            shape1: EnumParam::new("Osc 1 shape", ShapeP::of_dsp(d.shape1)),
            shape2: EnumParam::new("Osc 2 shape", ShapeP::of_dsp(d.shape2)),
            filter: EnumParam::new("Filter", FilterP::of_dsp(d.filter)),
            ratio: EnumParam::new("FM ratio", RatioP::of_dsp(d.ratio)),
            unison: IntParam::new("Unison voices", d.unison as i32, IntRange::Linear { min: 1, max: UNISON_MAX as i32 }),
        }
    }
}

impl BassParams {
    /// Writes the patch the parameters stand for into `p` (nothing is allocated: the name stays as it is).
    pub fn fill(&self, p: &mut Patch) {
        p.gain = self.gain.value();
        p.glide = self.glide.value();
        p.crossover = self.xover.value();
        p.drive = self.drive.value();
        p.amp.attack = self.amp_a.value();
        p.amp.decay = self.amp_d.value();
        p.amp.release = self.amp_r.value();
        p.amp.sustain = self.amp_s.value();
        p.pitch_amount = self.pitch.value();
        p.pitch_decay = self.pdecay.value();
        p.pitch_curve = self.pcurve.value();
        p.tone = self.tone.value();
        p.sub2 = self.sub2.value();
        p.sub3 = self.sub3.value();
        p.click = self.click.value();
        p.click_tone = self.click_tone.value();
        p.level2 = self.level2.value();
        p.semi2 = self.semi2.value();
        p.detune2 = self.detune2.value();
        p.pulse_width = self.pw.value();
        p.unison_detune = self.unison_detune.value();
        p.spread = self.spread.value();
        p.sub_level = self.sub_level.value();
        p.cutoff = self.cutoff.value();
        p.resonance = self.resonance.value();
        p.env_amount = self.env_amount.value();
        p.key_track = self.key_track.value();
        p.fenv.attack = self.fenv_a.value();
        p.fenv.decay = self.fenv_d.value();
        p.fenv.release = self.fenv_r.value();
        p.fenv.sustain = self.fenv_s.value();
        p.knock = self.knock.value();
        p.knock_decay = self.knock_decay.value();
        p.weight = self.weight.value();
        p.body = self.body.value();
        p.mode = self.mode.value().to_dsp();
        p.glide_mode = self.glide_mode.value().to_dsp();
        p.glide_curve = self.glide_curve.value().to_dsp();
        p.drive_type = self.drive_type.value().to_dsp();
        p.shape1 = self.shape1.value().to_dsp();
        p.shape2 = self.shape2.value().to_dsp();
        p.filter = self.filter.value().to_dsp();
        p.ratio = self.ratio.value().to_dsp();
        p.unison = self.unison.value().clamp(1, UNISON_MAX as i32) as usize;
    }
}

/// The plugin's state (nice-plug's JSON: every parameter's plain value) for a plugin that plays `p`, to start a channel
/// from: the host loads it as it loads any saved state.
pub fn state_json(p: &Patch) -> String {
    let sp = BassParams::default();
    let map = sp.param_map();
    let mut params = serde_json::Map::new();
    for (name, v) in patch_params(p) {
        let Some((id, ptr, _)) = map.iter().find(|(_, ptr, _)| {
            // SAFETY: the pointers point into `sp`, which lives to the end of the function.
            unsafe { ptr.name() == name }
        }) else {
            continue;
        };
        // SAFETY: as above.
        let value = unsafe {
            match ptr.step_count() {
                // A choice or a whole number: `v` counts from the lowest value.
                Some(_) => serde_json::json!({ "i32": (ptr.preview_plain(0.0) + v).round() as i32 }),
                None => serde_json::json!({ "f32": ptr.preview_plain(v) }),
            }
        };
        params.insert(id.clone(), value);
    }
    serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "params": params, "fields": {} }).to_string()
}

/// The parameter values (by parameter name) that make `p`, for a host that sets parameters by name (the presets): a
/// decimal parameter is given in the host's 0..1 range, a choice or a whole number as its index (a whole number counts
/// from its lowest value).
pub fn patch_params(p: &Patch) -> Vec<(&'static str, f32)> {
    let sp = BassParams::default();
    let n = |param: &FloatParam, v: f32| param.preview_normalized(v);
    vec![
        ("Master gain", n(&sp.gain, p.gain)),
        ("Glide", n(&sp.glide, p.glide)),
        ("Sub crossover", n(&sp.xover, p.crossover)),
        ("Drive", n(&sp.drive, p.drive)),
        ("Amp attack", n(&sp.amp_a, p.amp.attack)),
        ("Amp decay", n(&sp.amp_d, p.amp.decay)),
        ("Amp release", n(&sp.amp_r, p.amp.release)),
        ("Amp sustain", n(&sp.amp_s, p.amp.sustain)),
        ("Pitch drop", n(&sp.pitch, p.pitch_amount)),
        ("Pitch decay", n(&sp.pdecay, p.pitch_decay)),
        ("Pitch curve", n(&sp.pcurve, p.pitch_curve)),
        ("Tone", n(&sp.tone, p.tone)),
        ("2nd harmonic", n(&sp.sub2, p.sub2)),
        ("3rd harmonic", n(&sp.sub3, p.sub3)),
        ("Click", n(&sp.click, p.click)),
        ("Click tone", n(&sp.click_tone, p.click_tone)),
        ("Osc 2 level", n(&sp.level2, p.level2)),
        ("Osc 2 semitones", n(&sp.semi2, p.semi2)),
        ("Osc 2 detune", n(&sp.detune2, p.detune2)),
        ("Pulse width", n(&sp.pw, p.pulse_width)),
        ("Unison detune", n(&sp.unison_detune, p.unison_detune)),
        ("Unison spread", n(&sp.spread, p.spread)),
        ("Sub level", n(&sp.sub_level, p.sub_level)),
        ("Cutoff", n(&sp.cutoff, p.cutoff)),
        ("Resonance", n(&sp.resonance, p.resonance)),
        ("Filter envelope amount", n(&sp.env_amount, p.env_amount)),
        ("Filter key tracking", n(&sp.key_track, p.key_track)),
        ("Filter attack", n(&sp.fenv_a, p.fenv.attack)),
        ("Filter decay", n(&sp.fenv_d, p.fenv.decay)),
        ("Filter release", n(&sp.fenv_r, p.fenv.release)),
        ("Filter sustain", n(&sp.fenv_s, p.fenv.sustain)),
        ("Wood knock", n(&sp.knock, p.knock)),
        ("Knock decay", n(&sp.knock_decay, p.knock_decay)),
        ("Sub weight", n(&sp.weight, p.weight)),
        ("Body resonance", n(&sp.body, p.body)),
        ("Mode", ModeP::of_dsp(p.mode) as usize as f32),
        ("Glide mode", GlideModeP::of_dsp(p.glide_mode) as usize as f32),
        ("Glide curve", GlideCurveP::of_dsp(p.glide_curve) as usize as f32),
        ("Drive type", DriveP::of_dsp(p.drive_type) as usize as f32),
        ("Osc 1 shape", ShapeP::of_dsp(p.shape1) as usize as f32),
        ("Osc 2 shape", ShapeP::of_dsp(p.shape2) as usize as f32),
        ("Filter", FilterP::of_dsp(p.filter) as usize as f32),
        ("FM ratio", RatioP::of_dsp(p.ratio) as usize as f32),
        ("Unison voices", p.unison.saturating_sub(1) as f32),
    ]
}

pub struct ErosBass {
    params: Arc<BassParams>,
    bass: Bass,
}

impl Default for ErosBass {
    fn default() -> ErosBass {
        ErosBass { params: Arc::new(BassParams::default()), bass: Bass::new(44100.0) }
    }
}

impl ErosBass {
    fn event(&mut self, ev: NoteEvent<()>) {
        match ev {
            NoteEvent::NoteOn { key: Key::Number(note), velocity, .. } => self.bass.note_on(note, velocity),
            NoteEvent::NoteOff { key: Key::Number(note), .. } => self.bass.note_off(note),
            NoteEvent::MidiCC { cc: 120 | 123, .. } => self.bass.all_off(),
            _ => {}
        }
    }
}

impl Plugin for ErosBass {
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
    type Editor = editor::BassEditor;
    #[cfg(not(all(feature = "editor", any(target_os = "linux", target_os = "macos"))))]
    type Editor = ();
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    #[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        Some(editor::new(self.params.clone()))
    }

    fn activate(&mut self, _layout: &AudioIOLayout, config: &BufferConfig, _ctx: &mut impl ActivateContext<Self>) -> bool {
        self.bass.set_rate(config.sample_rate);
        true
    }

    fn reset(&mut self) {
        self.bass.all_off();
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let len = buffer.samples();
        let out = buffer.as_slice();
        for ch in out.iter_mut() {
            ch.fill(0.0);
        }
        let params = self.params.clone();
        params.fill(&mut self.bass.patch);
        let mut at = 0;
        while let Some(ev) = ctx.next_event() {
            let t = (ev.timing() as usize).min(len);
            if t > at {
                let (left, right) = out.split_at_mut(1);
                self.bass.render(&mut left[0][at..t], &mut right[0][at..t]);
                at = t;
            }
            self.event(ev);
        }
        if at < len {
            let (left, right) = out.split_at_mut(1);
            self.bass.render(&mut left[0][at..len], &mut right[0][at..len]);
        }
        if self.bass.active() { ProcessStatus::KeepAlive } else { ProcessStatus::Normal }
    }
}

impl ClapPlugin for ErosBass {
    const CLAP_ID: &'static str = "org.erosstudio.eros-bass";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Eros Studio's bass instrument: 808, bass and log drum");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Instrument, ClapFeature::Synthesizer, ClapFeature::Stereo];
}

impl Vst3Plugin for ErosBass {
    const VST3_CLASS_ID: [u8; 16] = *b"ErosStudioBass00";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Synth];
}

#[cfg(not(feature = "linked"))]
nice_export_clap!(ErosBass);
#[cfg(not(feature = "linked"))]
nice_export_vst3!(ErosBass);
os_plugkit::linked_clap_entry!(ErosBass);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_make_the_init_patch() {
        let p = BassParams::default();
        let mut got = Patch::default();
        p.fill(&mut got);
        assert_eq!(got, Patch::default());
    }

    #[test]
    fn every_patch_value_names_a_parameter() {
        let p = BassParams::default();
        let names: Vec<String> = p.param_map().iter().map(|(_, ptr, _)| unsafe { ptr.name().to_string() }).collect();
        for (n, _) in patch_params(&Patch::default()) {
            assert!(names.iter().any(|x| x == n), "{n}");
        }
        assert_eq!(patch_params(&Patch::default()).len(), names.len(), "every parameter has a value in a patch");
    }

    #[test]
    fn the_state_holds_every_parameter_of_a_patch() {
        let mut p = Patch::default();
        p.amp.release = 0.7;
        p.unison = 3;
        p.mode = Mode::LogDrum;
        let v: serde_json::Value = serde_json::from_str(&state_json(&p)).unwrap();
        let params = v["params"].as_object().unwrap();
        assert_eq!(params.len(), BassParams::default().param_map().len());
        assert!((params["ar"]["f32"].as_f64().unwrap() - 0.7).abs() < 1e-4);
        assert_eq!(params["unison"]["i32"], 3);
        assert_eq!(params["mode"]["i32"].as_i64().unwrap(), ModeP::of_dsp(Mode::LogDrum) as i64);
    }

    #[test]
    fn the_name_is_unchanged_by_filling() {
        let p = BassParams::default();
        let mut x = Patch::named("Mine".into());
        p.fill(&mut x);
        assert_eq!(x.name, "Mine");
    }
}
