// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros EQ: a 24-band dynamic equaliser as a VST3 / CLAP plugin (nice-plug). The sound is `os_dsp::eq24`; this crate
//! is the parameters and the glue. Every control of every band is a host-visible parameter with a clean name
//! (`band_1_freq`, `band_1_gain`, `band_1_q`, `band_1_type`, `band_1_slope`, `band_1_place`, `band_1_dyn_range`,
//! `band_1_dyn_thresh`, `band_1_depth`, `band_1_on`, up to `band_24_*`), so that the mixer's AUTO assistant and host automation can
//! set them.

#[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
pub mod editor;

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

use nice_plug::prelude::*;
use os_dsp::eq24::{Band, Eq, Kind, Phase, Place, BANDS, SLOPES};

/// The plugin's name as the host shows it.
pub const NAME_SHOWN: &str = "Eros EQ";

macro_rules! param_enum {
    ($name:ident, $target:ty, $($(#[$a:meta])* $v:ident => $t:expr),+ $(,)?) => {
        #[derive(Enum, PartialEq, Clone, Copy)]
        pub enum $name {
            $($(#[$a])* $v),+
        }
        impl $name {
            pub fn to_dsp(self) -> $target {
                match self { $($name::$v => $t),+ }
            }
        }
    };
}
param_enum!(
    KindP, Kind,
    Bell => Kind::Bell,
    #[name = "Low Shelf"] LowShelf => Kind::LowShelf,
    #[name = "High Shelf"] HighShelf => Kind::HighShelf,
    #[name = "Low Cut"] LowCut => Kind::LowCut,
    #[name = "High Cut"] HighCut => Kind::HighCut,
    Notch => Kind::Notch,
    #[name = "Band Pass"] BandPass => Kind::BandPass,
    #[name = "Tilt Shelf"] Tilt => Kind::Tilt,
);
param_enum!(
    PlaceP, Place,
    Stereo => Place::Stereo,
    Left => Place::Left,
    Right => Place::Right,
    Mid => Place::Mid,
    Side => Place::Side,
);
param_enum!(
    SlopeP, u8,
    #[name = "6 dB/oct"] S6 => 0,
    #[name = "12 dB/oct"] S12 => 1,
    #[name = "18 dB/oct"] S18 => 2,
    #[name = "24 dB/oct"] S24 => 3,
    #[name = "36 dB/oct"] S36 => 4,
    #[name = "48 dB/oct"] S48 => 5,
    #[name = "72 dB/oct"] S72 => 6,
    #[name = "96 dB/oct"] S96 => 7,
);

fn hz(v: f32) -> String {
    if v >= 1000.0 { format!("{:.2} kHz", v / 1000.0) } else { format!("{v:.0} Hz") }
}

#[derive(Params)]
pub struct BandParams {
    #[id = "on"]
    pub on: BoolParam,
    #[id = "type"]
    pub kind: EnumParam<KindP>,
    #[id = "freq"]
    pub freq: FloatParam,
    #[id = "gain"]
    pub gain: FloatParam,
    #[id = "q"]
    pub q: FloatParam,
    #[id = "slope"]
    pub slope: EnumParam<SlopeP>,
    #[id = "place"]
    pub place: EnumParam<PlaceP>,
    #[id = "dyn_range"]
    pub dyn_range: FloatParam,
    #[id = "dyn_thresh"]
    pub dyn_thresh: FloatParam,
    #[id = "depth"]
    pub depth: FloatParam,
}

impl BandParams {
    /// A band at its default: off, a Bell at `freq`, flat.
    fn new(freq: f32) -> BandParams {
        BandParams {
            on: BoolParam::new("Enabled", false),
            kind: EnumParam::new("Type", KindP::Bell),
            freq: FloatParam::new("Frequency", freq, FloatRange::Skewed { min: 10.0, max: 30000.0, factor: FloatRange::skew_factor(-2.5) })
                .with_value_to_string(Arc::new(hz)),
            gain: FloatParam::new("Gain", 0.0, FloatRange::Linear { min: -30.0, max: 30.0 }).with_unit(" dB").with_step_size(0.1),
            q: FloatParam::new("Q", 1.0, FloatRange::Skewed { min: 0.1, max: 40.0, factor: FloatRange::skew_factor(-1.5) })
                .with_value_to_string(Arc::new(|v| format!("{v:.2}"))),
            slope: EnumParam::new("Slope", SlopeP::S12),
            place: EnumParam::new("Stereo placement", PlaceP::Stereo),
            dyn_range: FloatParam::new("Dynamic range", 0.0, FloatRange::Linear { min: -24.0, max: 24.0 }).with_unit(" dB").with_step_size(0.1),
            dyn_thresh: FloatParam::new("Dynamic threshold", -30.0, FloatRange::Linear { min: -80.0, max: 0.0 }).with_unit(" dB").with_step_size(0.1),
            depth: FloatParam::new("Depth", 0.0, FloatRange::Linear { min: 0.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0))),
        }
    }

    pub fn to_band(&self) -> Band {
        Band {
            on: self.on.value(),
            kind: self.kind.value().to_dsp(),
            freq: self.freq.value(),
            gain_db: self.gain.value(),
            q: self.q.value(),
            slope: self.slope.value().to_dsp().min(SLOPES.len() as u8 - 1),
            place: self.place.value().to_dsp(),
            dyn_range_db: self.dyn_range.value(),
            dyn_thresh_db: self.dyn_thresh.value(),
            depth: self.depth.value(),
        }
    }
}

#[derive(Params)]
pub struct EqParams {
    #[nested(id_prefix = "band_1", group = "Band 1")]
    pub b1: BandParams,
    #[nested(id_prefix = "band_2", group = "Band 2")]
    pub b2: BandParams,
    #[nested(id_prefix = "band_3", group = "Band 3")]
    pub b3: BandParams,
    #[nested(id_prefix = "band_4", group = "Band 4")]
    pub b4: BandParams,
    #[nested(id_prefix = "band_5", group = "Band 5")]
    pub b5: BandParams,
    #[nested(id_prefix = "band_6", group = "Band 6")]
    pub b6: BandParams,
    #[nested(id_prefix = "band_7", group = "Band 7")]
    pub b7: BandParams,
    #[nested(id_prefix = "band_8", group = "Band 8")]
    pub b8: BandParams,
    #[nested(id_prefix = "band_9", group = "Band 9")]
    pub b9: BandParams,
    #[nested(id_prefix = "band_10", group = "Band 10")]
    pub b10: BandParams,
    #[nested(id_prefix = "band_11", group = "Band 11")]
    pub b11: BandParams,
    #[nested(id_prefix = "band_12", group = "Band 12")]
    pub b12: BandParams,
    #[nested(id_prefix = "band_13", group = "Band 13")]
    pub b13: BandParams,
    #[nested(id_prefix = "band_14", group = "Band 14")]
    pub b14: BandParams,
    #[nested(id_prefix = "band_15", group = "Band 15")]
    pub b15: BandParams,
    #[nested(id_prefix = "band_16", group = "Band 16")]
    pub b16: BandParams,
    #[nested(id_prefix = "band_17", group = "Band 17")]
    pub b17: BandParams,
    #[nested(id_prefix = "band_18", group = "Band 18")]
    pub b18: BandParams,
    #[nested(id_prefix = "band_19", group = "Band 19")]
    pub b19: BandParams,
    #[nested(id_prefix = "band_20", group = "Band 20")]
    pub b20: BandParams,
    #[nested(id_prefix = "band_21", group = "Band 21")]
    pub b21: BandParams,
    #[nested(id_prefix = "band_22", group = "Band 22")]
    pub b22: BandParams,
    #[nested(id_prefix = "band_23", group = "Band 23")]
    pub b23: BandParams,
    #[nested(id_prefix = "band_24", group = "Band 24")]
    pub b24: BandParams,
    #[id = "auto_gain"]
    pub auto_gain: BoolParam,
    /// Natural phase: the bands follow the analog curves up to Nyquist (off is Zero latency, the plain biquads).
    #[id = "natural"]
    pub natural: BoolParam,
    #[id = "output"]
    pub output: FloatParam,
    /// The band heard alone: 0 is none, 1..=24 a band.
    #[id = "solo"]
    pub solo: IntParam,
}

impl Default for EqParams {
    fn default() -> Self {
        // The bands start spread over the spectrum, so a band switched on lands somewhere useful.
        let at = |i: usize| 30.0 * (18000.0f32 / 30.0).powf(i as f32 / (BANDS - 1) as f32);
        EqParams {
            b1: BandParams::new(at(0)),
            b2: BandParams::new(at(1)),
            b3: BandParams::new(at(2)),
            b4: BandParams::new(at(3)),
            b5: BandParams::new(at(4)),
            b6: BandParams::new(at(5)),
            b7: BandParams::new(at(6)),
            b8: BandParams::new(at(7)),
            b9: BandParams::new(at(8)),
            b10: BandParams::new(at(9)),
            b11: BandParams::new(at(10)),
            b12: BandParams::new(at(11)),
            b13: BandParams::new(at(12)),
            b14: BandParams::new(at(13)),
            b15: BandParams::new(at(14)),
            b16: BandParams::new(at(15)),
            b17: BandParams::new(at(16)),
            b18: BandParams::new(at(17)),
            b19: BandParams::new(at(18)),
            b20: BandParams::new(at(19)),
            b21: BandParams::new(at(20)),
            b22: BandParams::new(at(21)),
            b23: BandParams::new(at(22)),
            b24: BandParams::new(at(23)),
            auto_gain: BoolParam::new("Auto gain", false),
            natural: BoolParam::new("Natural phase", false),
            output: FloatParam::new("Output", 0.0, FloatRange::Linear { min: -24.0, max: 24.0 }).with_unit(" dB").with_step_size(0.1),
            solo: IntParam::new("Solo band", 0, IntRange::Linear { min: 0, max: BANDS as i32 }),
        }
    }
}

impl EqParams {
    pub fn band(&self, i: usize) -> &BandParams {
        match i {
            0 => &self.b1,
            1 => &self.b2,
            2 => &self.b3,
            3 => &self.b4,
            4 => &self.b5,
            5 => &self.b6,
            6 => &self.b7,
            7 => &self.b8,
            8 => &self.b9,
            9 => &self.b10,
            10 => &self.b11,
            11 => &self.b12,
            12 => &self.b13,
            13 => &self.b14,
            14 => &self.b15,
            15 => &self.b16,
            16 => &self.b17,
            17 => &self.b18,
            18 => &self.b19,
            19 => &self.b20,
            20 => &self.b21,
            21 => &self.b22,
            22 => &self.b23,
            23 => &self.b24,
            _ => &self.b24,
        }
    }

    /// The engine's bands, auto gain and solo from the parameters; `true` when something changed.
    pub fn fill(&self, eq: &mut Eq) -> bool {
        let mut changed = false;
        for i in 0..BANDS {
            let b = self.band(i).to_band();
            if eq.bands[i] != b {
                eq.bands[i] = b;
                changed = true;
            }
        }
        let auto = self.auto_gain.value();
        if eq.auto_gain != auto {
            eq.auto_gain = auto;
            changed = true;
        }
        let phase = if self.natural.value() { Phase::Natural } else { Phase::Zero };
        if eq.phase != phase {
            eq.phase = phase;
            changed = true;
        }
        let solo = match self.solo.value() {
            n if n >= 1 => Some(n as usize - 1),
            _ => None,
        };
        eq.solo = solo;
        changed
    }
}

/// The audio the analyser reads: the last samples of the input and of the output, written by the audio thread and read
/// by the editor, with no lock (the editor may read a few samples that are half a block old, which a picture does not
/// mind).
pub struct Ring {
    buf: Vec<AtomicU32>,
    pos: AtomicUsize,
}

pub const RING: usize = 8192;

impl Ring {
    fn new() -> Ring {
        Ring { buf: (0..RING).map(|_| AtomicU32::new(0)).collect(), pos: AtomicUsize::new(0) }
    }

    /// The audio thread: appends `x`.
    pub fn push(&self, x: &[f32]) {
        let mut p = self.pos.load(Ordering::Relaxed);
        for v in x {
            self.buf[p].store(v.to_bits(), Ordering::Relaxed);
            p = (p + 1) % RING;
        }
        self.pos.store(p, Ordering::Release);
    }

    /// The editor: fills `out` with the latest `out.len()` samples, oldest first.
    pub fn latest(&self, out: &mut [f32]) {
        let end = self.pos.load(Ordering::Acquire);
        let n = out.len().min(RING);
        for (i, o) in out.iter_mut().take(n).enumerate() {
            *o = f32::from_bits(self.buf[(end + RING - n + i) % RING].load(Ordering::Relaxed));
        }
    }
}

/// What the audio thread shows the editor.
pub struct Shared {
    /// Before and after the EQ, left and right.
    pub pre: [Ring; 2],
    pub post: [Ring; 2],
    pub rate: AtomicU32,
}

impl Shared {
    fn new() -> Shared {
        Shared { pre: [Ring::new(), Ring::new()], post: [Ring::new(), Ring::new()], rate: AtomicU32::new(48000) }
    }

    pub fn rate(&self) -> f32 {
        self.rate.load(Ordering::Relaxed) as f32
    }
}

pub struct ErosEq {
    params: Arc<EqParams>,
    eq: Eq,
    shared: Arc<Shared>,
}

impl Default for ErosEq {
    fn default() -> Self {
        ErosEq { params: Arc::new(EqParams::default()), eq: Eq::new(44100.0), shared: Arc::new(Shared::new()) }
    }
}

impl Plugin for ErosEq {
    const NAME: &'static str = NAME_SHOWN;
    const VENDOR: &'static str = "Eros Studio";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: NonZeroU32::new(2),
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];
    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    #[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
    type Editor = os_panel::app::AppEditor;
    #[cfg(not(all(feature = "editor", any(target_os = "linux", target_os = "macos"))))]
    type Editor = ();
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    #[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        Some(editor::new(self.params.clone(), self.shared.clone()))
    }

    fn activate(&mut self, _layout: &AudioIOLayout, config: &BufferConfig, _ctx: &mut impl ActivateContext<Self>) -> bool {
        self.eq.set_rate(config.sample_rate);
        self.shared.rate.store(config.sample_rate as u32, Ordering::Relaxed);
        self.params.fill(&mut self.eq);
        self.eq.update_all();
        true
    }

    fn reset(&mut self) {
        self.eq.reset();
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, _ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        if self.params.fill(&mut self.eq) {
            self.eq.update_all();
        }
        let out = 10f32.powf(self.params.output.value() / 20.0);
        let slices = buffer.as_slice();
        if let [l, r, ..] = slices {
            self.shared.pre[0].push(l);
            self.shared.pre[1].push(r);
            self.eq.process(l, r);
            if out != 1.0 {
                l.iter_mut().chain(r.iter_mut()).for_each(|x| *x *= out);
            }
            self.shared.post[0].push(l);
            self.shared.post[1].push(r);
        }
        ProcessStatus::Normal
    }
}

impl ClapPlugin for ErosEq {
    const CLAP_ID: &'static str = "org.erosstudio.eros-eq";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Eros Studio's 24-band dynamic equaliser");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::AudioEffect, ClapFeature::Equalizer, ClapFeature::Stereo];
}

impl Vst3Plugin for ErosEq {
    const VST3_CLASS_ID: [u8; 16] = *b"ErosStudioEQ0000";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Eq];
}

#[cfg(not(feature = "linked"))]
nice_export_clap!(ErosEq);
#[cfg(not(feature = "linked"))]
nice_export_vst3!(ErosEq);
os_plugkit::linked_clap_entry!(ErosEq);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_band_has_clean_parameter_names() {
        let p = EqParams::default();
        let map = p.param_map();
        let ids: std::collections::HashSet<_> = map.iter().map(|(id, _, _)| id.clone()).collect();
        assert_eq!(ids.len(), map.len(), "no id repeats");
        for n in 1..=BANDS {
            for what in ["on", "type", "freq", "gain", "q", "slope", "place", "dyn_range", "dyn_thresh", "depth"] {
                let id = format!("band_{n}_{what}");
                assert!(ids.contains(&id), "no parameter {id}");
            }
        }
        for id in ["auto_gain", "natural", "output", "solo"] {
            assert!(ids.contains(id), "no parameter {id}");
        }
        assert_eq!(map.len(), BANDS * 10 + 4);
    }

    #[test]
    fn the_rings_hand_over_the_latest_samples() {
        let ring = Ring::new();
        let first: Vec<f32> = (0..5000).map(|i| i as f32).collect();
        ring.push(&first);
        ring.push(&first);
        let mut out = [0.0; 4];
        ring.latest(&mut out);
        assert_eq!(out, [4996.0, 4997.0, 4998.0, 4999.0]);
        let mut many = vec![0.0; RING];
        ring.latest(&mut many);
        assert_eq!(many[RING - 1], 4999.0);
        assert_eq!(many[RING - 5000], 0.0);
    }

    #[test]
    fn the_defaults_are_flat_and_the_bands_spread_over_the_spectrum() {
        let p = EqParams::default();
        let mut eq = Eq::new(48000.0);
        p.fill(&mut eq);
        eq.update_all();
        assert!((20..1000).step_by(97).all(|f| eq.response_db(f as f32).abs() < 1e-3));
        let freqs: Vec<f32> = (0..BANDS).map(|i| p.band(i).freq.value()).collect();
        assert!(freqs.windows(2).all(|w| w[0] < w[1]));
        assert!(freqs[0] < 40.0 && freqs[BANDS - 1] > 15000.0);
    }

    #[test]
    fn a_band_from_the_parameters_shapes_the_sound() {
        let p = EqParams::default();
        let mut eq = Eq::new(48000.0);
        // Band 3 as the host sets it: on, a 6 dB Bell.
        let set = |param: &FloatParam, plain: f32| {
            // SAFETY: `param` is alive and nothing else touches it; the host sets values through the same call.
            unsafe { param.as_ptr()._internal_set_normalized_value(param.preview_normalized(plain)) };
        };
        // SAFETY: as above.
        unsafe { p.b3.on.as_ptr()._internal_set_normalized_value(1.0) };
        set(&p.b3.freq, 2000.0);
        set(&p.b3.gain, 6.0);
        assert!(p.fill(&mut eq));
        eq.update_all();
        assert!((eq.response_db(2000.0) - 6.0).abs() < 0.2, "{}", eq.response_db(2000.0));
        assert!(!p.fill(&mut eq), "nothing changed the second time");
    }
}
