// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Synth: Eros Studio's modular synthesizer as a VST3 / CLAP plugin (nice-plug). The sound is `os_dsp::lego`: a
//! graph of sources, processors and modulators. The graph is the plugin's saved state (its `.esynth` text, a persisted
//! field) and is edited through [`Shared`]; what the host sees and automates is the output section and eight macros,
//! which any modulator can be routed from.

#[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
pub mod editor;

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use nice_plug::midi::Key;
use nice_plug::prelude::*;
use os_dsp::lego::{Adsr, Command, Graph, Lego, MACROS};

/// The synth's name as the host shows it.
pub const NAME_SHOWN: &str = "Eros Synth";

fn pct(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0)))
}

fn secs(name: &str, default: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Skewed { min: 0.0, max, factor: FloatRange::skew_factor(-2.0) })
        .with_unit(" s")
        .with_value_to_string(Arc::new(|v| format!("{v:.2}")))
}

#[derive(Enum, PartialEq, Clone, Copy)]
pub enum OverP {
    #[name = "1x"]
    X1,
    #[name = "2x"]
    X2,
    #[name = "4x"]
    X4,
}

#[derive(Params)]
pub struct SynthParams {
    #[id = "gain"]
    pub gain: FloatParam,
    #[id = "glide"]
    pub glide: FloatParam,
    #[id = "aa"]
    pub amp_a: FloatParam,
    #[id = "ad"]
    pub amp_d: FloatParam,
    #[id = "as"]
    pub amp_s: FloatParam,
    #[id = "ar"]
    pub amp_r: FloatParam,
    #[id = "softclip"]
    pub softclip: FloatParam,
    #[id = "over"]
    pub oversample: EnumParam<OverP>,
    #[id = "dither"]
    pub dither: BoolParam,
    #[id = "m1"]
    pub m1: FloatParam,
    #[id = "m2"]
    pub m2: FloatParam,
    #[id = "m3"]
    pub m3: FloatParam,
    #[id = "m4"]
    pub m4: FloatParam,
    #[id = "m5"]
    pub m5: FloatParam,
    #[id = "m6"]
    pub m6: FloatParam,
    #[id = "m7"]
    pub m7: FloatParam,
    #[id = "m8"]
    pub m8: FloatParam,
    /// The graph, as `.esynth` text (empty: the Init sound).
    #[persist = "graph"]
    pub graph: Arc<RwLock<String>>,
}

impl Default for SynthParams {
    fn default() -> SynthParams {
        let d = Graph::default().master;
        let m = |n: &str| pct(n, 0.0);
        SynthParams {
            gain: pct("Master gain", d.gain),
            glide: secs("Glide", d.glide, 2.0),
            amp_a: secs("Amp attack", d.amp.attack, 8.0),
            amp_d: secs("Amp decay", d.amp.decay, 8.0),
            amp_s: pct("Amp sustain", d.amp.sustain),
            amp_r: secs("Amp release", d.amp.release, 10.0),
            softclip: pct("Soft clip", d.softclip),
            oversample: EnumParam::new("Oversampling", OverP::X1),
            dither: BoolParam::new("Dither", d.dither),
            m1: m("Macro 1"),
            m2: m("Macro 2"),
            m3: m("Macro 3"),
            m4: m("Macro 4"),
            m5: m("Macro 5"),
            m6: m("Macro 6"),
            m7: m("Macro 7"),
            m8: m("Macro 8"),
            graph: Arc::new(RwLock::new(String::new())),
        }
    }
}

impl SynthParams {
    fn macros(&self) -> [&FloatParam; MACROS] {
        [&self.m1, &self.m2, &self.m3, &self.m4, &self.m5, &self.m6, &self.m7, &self.m8]
    }

    /// Writes the output section the parameters stand for into `g` (nothing is allocated).
    pub fn fill(&self, g: &mut Graph) {
        let m = &mut g.master;
        m.gain = self.gain.value();
        m.glide = self.glide.value();
        m.amp = Adsr { attack: self.amp_a.value(), decay: self.amp_d.value(), sustain: self.amp_s.value(), release: self.amp_r.value() };
        m.softclip = self.softclip.value();
        m.oversample = match self.oversample.value() {
            OverP::X1 => 1,
            OverP::X2 => 2,
            OverP::X4 => 4,
        };
        m.dither = self.dither.value();
        for (slot, p) in m.macros.iter_mut().zip(self.macros()) {
            *slot = p.value();
        }
    }
}

/// The state file of a plugin holding `g`: the parameters and the graph, as the host's state (`Body::State`) of a preset.
pub fn state_json(g: &Graph) -> String {
    let m = &g.master;
    let mut params = serde_json::Map::new();
    let mut f = |k: &str, v: f64| {
        params.insert(k.into(), serde_json::json!({ "f32": v }));
    };
    f("gain", f64::from(m.gain));
    f("glide", f64::from(m.glide));
    f("aa", f64::from(m.amp.attack));
    f("ad", f64::from(m.amp.decay));
    f("as", f64::from(m.amp.sustain));
    f("ar", f64::from(m.amp.release));
    f("softclip", f64::from(m.softclip));
    for (i, v) in m.macros.iter().enumerate() {
        f(&format!("m{}", i + 1), f64::from(*v));
    }
    params.insert("over".into(), serde_json::json!({ "i32": match m.oversample { 4 => 2, 2 => 1, _ => 0 } }));
    params.insert("dither".into(), serde_json::json!({ "bool": m.dither }));
    let text = serde_json::to_string(&g.to_text()).unwrap_or_default();
    serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "params": params, "fields": { "graph": text } }).to_string()
}

/// What the editor and the audio thread share: the editor's graph, and a mailbox that hands a copy over without a lock
/// the audio thread would wait for (it only tries).
/// Samples the oscilloscope keeps (each is 8 output samples apart).
pub const SCOPE: usize = 256;
/// The virtual keyboard's lowest note and how many keys it has.
pub const KEY_LOW: u8 = 48;
pub const KEY_COUNT: u8 = 37;

pub struct Shared {
    /// Meters the audio thread writes and the editor reads.
    cpu: AtomicU32,
    voices: AtomicU32,
    scope: Vec<AtomicU32>,
    scope_at: AtomicUsize,
    /// Keys the editor's keyboard pressed / released since the audio thread last looked (bit n: note `KEY_LOW + n`).
    keys_on: AtomicU64,
    keys_off: AtomicU64,
    graph: Mutex<Graph>,
    mailbox: Mutex<Box<Graph>>,
    dirty: AtomicBool,
    text: Arc<RwLock<String>>,
}

impl Shared {
    fn new(text: Arc<RwLock<String>>) -> Shared {
        Shared {
            cpu: AtomicU32::new(0),
            voices: AtomicU32::new(0),
            scope: (0..SCOPE).map(|_| AtomicU32::new(0)).collect(),
            scope_at: AtomicUsize::new(0),
            keys_on: AtomicU64::new(0),
            keys_off: AtomicU64::new(0),
            graph: Mutex::new(Graph::default()), mailbox: Mutex::new(Box::new(Graph::default())), dirty: AtomicBool::new(false),
            text,
        }
    }

    /// The graph as it is now.
    pub fn snapshot(&self) -> Graph {
        self.graph.lock().map(|g| g.clone()).unwrap_or_default()
    }

    fn publish(&self, g: &Graph) {
        if let Ok(mut t) = self.text.write() {
            *t = g.to_text();
        }
        if let Ok(mut mb) = self.mailbox.lock() {
            **mb = g.clone();
        }
        self.dirty.store(true, Ordering::Release);
    }

    /// Applies an edit (the `EngineCommand`); false when it does not fit.
    pub fn edit(&self, c: Command) -> bool {
        let Ok(mut g) = self.graph.lock() else { return false };
        let ok = g.apply(c);
        if ok {
            self.publish(&g);
        }
        ok
    }

    /// Replaces the whole graph.
    pub fn set(&self, g: Graph) {
        if let Ok(mut cur) = self.graph.lock() {
            *cur = g;
            self.publish(&cur);
        }
    }

    /// Takes the graph from the saved text (the Init sound when there is none).
    fn load_text(&self) {
        let text = self.text.read().map(|t| t.clone()).unwrap_or_default();
        let g = if text.trim().is_empty() { Graph::default() } else { Graph::from_text(&text).0 };
        self.set(g);
    }

    /// The share of the block's time the audio thread used (0..1, smoothed).
    pub fn cpu(&self) -> f32 {
        f32::from_bits(self.cpu.load(Ordering::Relaxed))
    }

    /// Voices sounding.
    pub fn voices(&self) -> u32 {
        self.voices.load(Ordering::Relaxed)
    }

    /// The last `SCOPE` output samples, oldest first.
    pub fn scope(&self) -> Vec<f32> {
        let at = self.scope_at.load(Ordering::Relaxed);
        (0..SCOPE).map(|i| f32::from_bits(self.scope[(at + i) % SCOPE].load(Ordering::Relaxed))).collect()
    }

    /// The editor's keyboard: a key goes down / up.
    pub fn press(&self, note: u8) {
        if (KEY_LOW..KEY_LOW + KEY_COUNT).contains(&note) {
            self.keys_on.fetch_or(1 << (note - KEY_LOW), Ordering::AcqRel);
        }
    }

    pub fn release(&self, note: u8) {
        if (KEY_LOW..KEY_LOW + KEY_COUNT).contains(&note) {
            self.keys_off.fetch_or(1 << (note - KEY_LOW), Ordering::AcqRel);
        }
    }

    /// The audio thread: the notes the editor's keyboard played, and the meters.
    fn keys(&self, engine: &mut Lego) {
        let (on, off) = (self.keys_on.swap(0, Ordering::AcqRel), self.keys_off.swap(0, Ordering::AcqRel));
        for n in 0..KEY_COUNT {
            if on >> n & 1 == 1 {
                engine.note_on(KEY_LOW + n, 0.8);
            }
            if off >> n & 1 == 1 {
                engine.note_off(KEY_LOW + n);
            }
        }
    }

    fn meter(&self, left: &[f32], took: f32, voices: usize) {
        let at = self.scope_at.load(Ordering::Relaxed);
        let mut n = 0;
        for v in left.iter().step_by(8) {
            self.scope[(at + n) % SCOPE].store(v.to_bits(), Ordering::Relaxed);
            n += 1;
        }
        self.scope_at.store((at + n) % SCOPE, Ordering::Relaxed);
        let old = self.cpu();
        self.cpu.store((old * 0.9 + took.clamp(0.0, 1.0) * 0.1).to_bits(), Ordering::Relaxed);
        self.voices.store(voices as u32, Ordering::Relaxed);
    }

    /// The audio thread: takes a new graph if the editor made one.
    fn deliver(&self, engine: &mut Lego) {
        if !self.dirty.swap(false, Ordering::Acquire) {
            return;
        }
        match self.mailbox.try_lock() {
            Ok(mut mb) => engine.swap_graph(&mut mb),
            Err(_) => self.dirty.store(true, Ordering::Release),
        }
    }
}

pub struct ErosSynth {
    params: Arc<SynthParams>,
    shared: Arc<Shared>,
    engine: Lego,
    rate: f32,
}

impl Default for ErosSynth {
    fn default() -> ErosSynth {
        let params = Arc::new(SynthParams::default());
        let shared = Arc::new(Shared::new(params.graph.clone()));
        shared.load_text();
        ErosSynth { params, shared, engine: Lego::new(44100.0), rate: 44100.0 }
    }
}

impl ErosSynth {
    fn event(&mut self, ev: NoteEvent<()>) {
        match ev {
            NoteEvent::NoteOn { key: Key::Number(note), velocity, .. } => self.engine.note_on(note, velocity),
            NoteEvent::NoteOff { key: Key::Number(note), .. } => self.engine.note_off(note),
            NoteEvent::MidiCC { cc: 120 | 123, .. } => self.engine.all_off(),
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
        self.rate = config.sample_rate;
        self.engine.set_rate(config.sample_rate);
        // The state the host restored names the graph.
        self.shared.load_text();
        self.shared.deliver(&mut self.engine);
        true
    }

    fn reset(&mut self) {
        self.engine.all_off();
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let started = std::time::Instant::now();
        let len = buffer.samples();
        let out = buffer.as_slice();
        for ch in out.iter_mut() {
            ch.fill(0.0);
        }
        self.shared.deliver(&mut self.engine);
        self.shared.keys(&mut self.engine);
        let params = self.params.clone();
        params.fill(&mut self.engine.graph);
        if let Some(t) = ctx.transport().tempo {
            self.engine.set_tempo(t as f32);
        }
        let mut at = 0;
        while let Some(ev) = ctx.next_event() {
            let t = (ev.timing() as usize).min(len);
            if t > at {
                let (left, right) = out.split_at_mut(1);
                self.engine.render(&mut left[0][at..t], &mut right[0][at..t]);
                at = t;
            }
            self.event(ev);
        }
        if at < len {
            let (left, right) = out.split_at_mut(1);
            self.engine.render(&mut left[0][at..len], &mut right[0][at..len]);
        }
        let voices = self.engine.active_voices();
        self.shared.meter(&out[0][..len], started.elapsed().as_secs_f32() / (len as f32 / self.rate).max(1e-6), voices);
        if voices > 0 { ProcessStatus::KeepAlive } else { ProcessStatus::Normal }
    }
}

impl ClapPlugin for ErosSynth {
    const CLAP_ID: &'static str = "org.erosstudio.eros-synth";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Eros Studio's modular synthesizer");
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
    use os_dsp::lego::{Filter, Proc};

    #[test]
    fn the_defaults_make_the_init_output_section() {
        let p = SynthParams::default();
        let mut g = Graph::default();
        let before = g.master;
        p.fill(&mut g);
        assert_eq!(g.master, before);
    }

    #[test]
    fn an_edit_reaches_the_audio_thread_and_the_saved_text() {
        let params = SynthParams::default();
        let shared = Shared::new(params.graph.clone());
        shared.load_text();
        let mut engine = Lego::new(48000.0);
        assert!(shared.edit(Command::AddProc(Proc::filter(Filter::Hp12))));
        shared.deliver(&mut engine);
        assert_eq!(engine.graph.n_proc, 2, "the engine has the edited graph");
        assert!(params.graph.read().unwrap().contains("hp12"), "the text to save has it");
        // A restored text gives the same graph back.
        let again = Shared::new(params.graph.clone());
        again.load_text();
        assert_eq!(again.snapshot().n_proc, 2);
        assert!(!shared.edit(Command::Remove(os_dsp::lego::Column::Proc, 9)));
    }

    #[test]
    fn the_state_json_names_real_parameters_and_the_graph() {
        let g = os_dsp::lego::factory().remove(0);
        let v: serde_json::Value = serde_json::from_str(&state_json(&g)).unwrap();
        let p = SynthParams::default();
        let ids: Vec<String> = p.param_map().into_iter().map(|(id, _, _)| id).collect();
        for k in v["params"].as_object().unwrap().keys() {
            assert!(ids.contains(k), "{k}");
        }
        assert_eq!(ids.len(), v["params"].as_object().unwrap().len(), "a value for every parameter");
        let text: String = serde_json::from_str(v["fields"]["graph"].as_str().unwrap()).unwrap();
        assert_eq!(Graph::from_text(&text).0.name, g.name);
    }
}
