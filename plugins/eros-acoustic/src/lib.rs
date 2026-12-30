// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Acoustic: plucked and strummed string instruments (nylon, steel and clean guitar, acoustic bass, harp, ukulele) by physical
//! modelling, with no samples. The engine is `os_dsp::acoustic`; the sound is a patch (`.eacoustic`, a few hundred bytes) saved in the
//! state. The host's controls move the patch's own values (Pick pos, Body size, Fret noise, Strum, Brightness, Decay, Mic, Ambience).
//! Struck instruments (piano, electric piano, marimba, vibraphone, kalimba) play every note at once; the pedal (CC 64) lifts the dampers.
//! Bowed instruments (violin, viola, cello, double bass) hold a note for as long as the key is down: the modulation wheel (CC 1) adds
//! vibrato, the channel pressure presses the bow harder, velocity is the bow's speed, and overlapping notes slide on one bow (Legato).
//! MIDI: notes 12 to 16 are keyswitches (Normal, Palm mute, Harmonic, Slide, Legato), notes that arrive together are strummed over the
//! instrument's real strings, the sustain pedal lets the strings ring.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use nice_plug::midi::Key;
use nice_plug::prelude::*;
use os_dsp::acoustic::{self as ac, Art, BodyKind, Engine, Instrument, Patch, COUNT, MAX_STRINGS};

#[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
pub mod editor;

pub const NAME_SHOWN: &str = "Eros Acoustic";

#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum Artic {
    #[name = "Normal"]
    Normal,
    #[name = "Palm mute"]
    PalmMute,
    #[name = "Harmonic"]
    Harmonic,
    #[name = "Slide"]
    Slide,
    #[name = "Legato"]
    Legato,
}

impl Artic {
    pub fn art(self) -> Art {
        match self {
            Artic::Normal => Art::Normal,
            Artic::PalmMute => Art::PalmMute,
            Artic::Harmonic => Art::Harmonic,
            Artic::Slide => Art::Slide,
            Artic::Legato => Art::Legato,
        }
    }
}

#[derive(Params)]
pub struct AcousticParams {
    #[id = "gain"]
    pub gain: FloatParam,
    #[id = "artic"]
    pub artic: EnumParam<Artic>,
    /// Offsets of the patch's own values: -1 to 1 is half of the value's range each way.
    #[id = "pick"]
    pub pick: FloatParam,
    #[id = "size"]
    pub size: FloatParam,
    #[id = "fret"]
    pub fret: FloatParam,
    #[id = "strum"]
    pub strum: FloatParam,
    #[id = "bright"]
    pub bright: FloatParam,
    #[id = "decay"]
    pub decay: FloatParam,
    #[id = "mic"]
    pub mic: FloatParam,
    #[id = "amb"]
    pub amb: FloatParam,
    /// The patch as `.eacoustic` text.
    #[persist = "patch"]
    pub patch: Arc<RwLock<String>>,
}

impl Default for AcousticParams {
    fn default() -> AcousticParams {
        let pct = || Arc::new(|v: f32| format!("{:+.0} %", v * 100.0)) as Arc<dyn Fn(f32) -> String + Send + Sync>;
        let off = |name: &str| FloatParam::new(name, 0.0, FloatRange::Linear { min: -1.0, max: 1.0 }).with_value_to_string(pct());
        AcousticParams {
            gain: FloatParam::new("Gain", 0.8, FloatRange::Linear { min: 0.0, max: 1.5 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0))),
            artic: EnumParam::new("Articulation", Artic::Normal),
            pick: off("Pick pos"),
            size: off("Body size"),
            fret: off("Fret noise"),
            strum: off("Strum speed"),
            bright: off("Brightness"),
            decay: off("Decay"),
            mic: off("Mic position"),
            amb: off("Ambience"),
            patch: Arc::new(RwLock::new(String::new())),
        }
    }
}

/// What the audio thread needs of a patch, without text.
#[derive(Clone, Copy)]
pub struct Base {
    pub instrument: Instrument,
    pub body: BodyKind,
    pub v: [f32; COUNT],
}

impl AcousticParams {
    /// The patch's numbers moved by the host's controls.
    pub fn apply(&self, base: &Base, out: &mut Patch) {
        out.instrument = base.instrument;
        out.body = base.body;
        out.v = base.v;
        let mut add = |i: usize, off: f32| {
            let f = &ac::INFO[i];
            out.v[i] = (out.v[i] + off * (f.max - f.min) * 0.5).clamp(f.min, f.max);
        };
        add(ac::PICK, self.pick.value());
        add(ac::SIZE, self.size.value());
        add(ac::FRET, self.fret.value());
        add(ac::STRUM, self.strum.value());
        add(ac::BRIGHT, self.bright.value());
        add(ac::DECAY, self.decay.value());
        add(ac::MIC, self.mic.value());
        add(ac::AMB, self.amb.value());
    }
}

/// What the editor and the audio thread share.
pub struct Shared {
    patch: Mutex<Patch>,
    base: Mutex<Base>,
    text: Arc<RwLock<String>>,
    /// Each string's level and pitch, for the picture.
    levels: [AtomicU32; MAX_STRINGS],
    hz: [AtomicU32; MAX_STRINGS],
    strings: AtomicU32,
    art: AtomicU32,
    /// What the editor asks to hear: 0 nothing, 1 a note, 2 a chord.
    audition: AtomicU32,
}

impl Shared {
    pub fn new(text: Arc<RwLock<String>>) -> Shared {
        let patch = Patch::new(Instrument::Nylon);
        Shared {
            base: Mutex::new(Base { instrument: patch.instrument, body: patch.body, v: patch.v }),
            patch: Mutex::new(patch),
            text,
            levels: std::array::from_fn(|_| AtomicU32::new(0)),
            hz: std::array::from_fn(|_| AtomicU32::new(0)),
            strings: AtomicU32::new(0),
            art: AtomicU32::new(0),
            audition: AtomicU32::new(0),
        }
    }

    pub fn patch(&self) -> Patch {
        self.patch.lock().map(|p| p.clone()).unwrap_or_else(|_| Patch::new(Instrument::Nylon))
    }

    /// Changes the sound (`f` edits the patch); it is saved in the state.
    pub fn edit(&self, f: impl FnOnce(&mut Patch)) {
        let Ok(mut p) = self.patch.lock() else { return };
        f(&mut p);
        p.clamp();
        if let Ok(mut t) = self.text.write() {
            *t = p.to_text();
        }
        if let Ok(mut b) = self.base.lock() {
            *b = Base { instrument: p.instrument, body: p.body, v: p.v };
        }
    }

    pub fn set_patch(&self, patch: Patch) {
        self.edit(|p| *p = patch);
    }

    /// Takes the saved state's patch, if there is one.
    pub fn load_state(&self) {
        let text = self.text.read().map(|t| t.clone()).unwrap_or_default();
        if !text.trim().is_empty() {
            let (p, _) = Patch::from_text(&text);
            self.set_patch(p);
        }
    }

    fn base(&self) -> Option<Base> {
        self.base.try_lock().ok().map(|b| *b)
    }

    /// (level, Hz) of string `i`.
    pub fn string(&self, i: usize) -> (f32, f32) {
        (f32::from_bits(self.levels.get(i).map_or(0, |a| a.load(Ordering::Relaxed))), f32::from_bits(self.hz.get(i).map_or(0, |a| a.load(Ordering::Relaxed))))
    }

    pub fn string_count(&self) -> usize {
        self.strings.load(Ordering::Relaxed) as usize
    }

    /// Asks the plugin to play a note (`false`) or a chord (`true`) of the instrument, to hear the sound.
    pub fn audition(&self, chord: bool) {
        self.audition.store(if chord { 2 } else { 1 }, Ordering::Release);
    }

    /// The notes of the audition for `instrument`.
    pub fn audition_notes(instrument: Instrument, chord: bool) -> &'static [u8] {
        match (instrument, chord) {
            (Instrument::Bass, _) => &[33],
            (Instrument::Ukulele, true) => &[60, 64, 67, 72],
            (Instrument::Ukulele, false) => &[69],
            (Instrument::Harp, true) => &[48, 55, 60, 64, 67, 72],
            (Instrument::Harp, false) => &[64],
            (Instrument::Piano | Instrument::EPiano, true) => &[48, 60, 64, 67, 72],
            (Instrument::Marimba | Instrument::Vibes, true) => &[60, 64, 67, 72],
            (Instrument::Kalimba, true) => &[67, 72, 76, 79],
            (Instrument::Piano | Instrument::EPiano | Instrument::Marimba | Instrument::Vibes, false) => &[60],
            (Instrument::Kalimba, false) => &[72],
            (Instrument::Violin, true) => &[64, 69, 76],
            (Instrument::Violin, false) => &[69],
            (Instrument::Viola, true) => &[57, 64, 69],
            (Instrument::Viola, false) => &[57],
            (Instrument::Cello, true) => &[36, 43, 52],
            (Instrument::Cello, false) => &[45],
            (Instrument::Contrabass, _) => &[33],
            (Instrument::Flute, true) => &[72, 76, 79],
            (Instrument::Flute, false) => &[76],
            (Instrument::Clarinet, true) => &[55, 59, 62],
            (Instrument::Clarinet, false) => &[62],
            (Instrument::Sax, true) => &[55, 59, 62],
            (Instrument::Sax, false) => &[62],
            (Instrument::Trumpet, true) => &[60, 64, 67],
            (Instrument::Trumpet, false) => &[67],
            (_, true) => &[40, 47, 52, 56, 59, 64],
            (_, false) => &[52],
        }
    }

    /// The articulation in use (a keyswitch changes it).
    pub fn art(&self) -> Art {
        Art::ALL[(self.art.load(Ordering::Relaxed) as usize).min(Art::ALL.len() - 1)]
    }
}

pub struct ErosAcoustic {
    params: Arc<AcousticParams>,
    shared: Arc<Shared>,
    engine: Engine,
    scratch: Patch,
    last_artic: Artic,
    /// The notes of the audition now sounding and the samples until they are released.
    heard: Vec<u8>,
    heard_left: u32,
}

impl Default for ErosAcoustic {
    fn default() -> ErosAcoustic {
        let params = Arc::new(AcousticParams::default());
        let shared = Arc::new(Shared::new(params.patch.clone()));
        ErosAcoustic { params, shared, engine: Engine::new(44100.0), scratch: Patch::new(Instrument::Nylon), last_artic: Artic::Normal, heard: Vec::with_capacity(8), heard_left: 0 }
    }
}

impl ErosAcoustic {
    fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        let gain = self.params.gain.value();
        self.engine.render(l, r);
        for x in l.iter_mut().chain(r.iter_mut()) {
            *x *= gain;
        }
    }

    fn release_heard(&mut self) {
        for i in 0..self.heard.len() {
            let n = self.heard[i];
            self.engine.note_off(n);
        }
        self.heard.clear();
    }

    fn publish(&self) {
        let n = self.engine.string_count();
        self.shared.strings.store(n as u32, Ordering::Relaxed);
        for i in 0..n.min(MAX_STRINGS) {
            let (amp, hz, _) = self.engine.string_state(i);
            self.shared.levels[i].store(amp.to_bits(), Ordering::Relaxed);
            self.shared.hz[i].store(hz.to_bits(), Ordering::Relaxed);
        }
        let a = Art::ALL.iter().position(|a| *a == self.engine.articulation()).unwrap_or(0);
        self.shared.art.store(a as u32, Ordering::Relaxed);
    }
}

impl Plugin for ErosAcoustic {
    const NAME: &'static str = NAME_SHOWN;
    const VENDOR: &'static str = "Eros Studio";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout { main_input_channels: None, main_output_channels: std::num::NonZeroU32::new(2), ..AudioIOLayout::const_default() }];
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
        self.engine.set_rate(config.sample_rate);
        self.shared.load_state();
        true
    }

    fn reset(&mut self) {
        self.engine.all_off();
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let len = buffer.samples();
        for ch in buffer.as_slice().iter_mut() {
            ch.fill(0.0);
        }
        if let Some(base) = self.shared.base() {
            self.params.apply(&base, &mut self.scratch);
            self.engine.set_patch(&self.scratch);
        }
        // The articulation of the host's control, when the control moves; a keyswitch moves it too.
        let artic = self.params.artic.value();
        if artic != self.last_artic {
            self.last_artic = artic;
            self.engine.set_articulation(artic.art());
        }
        // What the editor asked to hear.
        match self.shared.audition.swap(0, Ordering::Acquire) {
            0 => {}
            k => {
                self.release_heard();
                for n in Shared::audition_notes(self.scratch.instrument, k == 2) {
                    self.engine.note_on(*n, 0.8);
                    self.heard.push(*n);
                }
                self.heard_left = (1.2 * 44100.0) as u32;
            }
        }
        if self.heard_left > 0 {
            self.heard_left = self.heard_left.saturating_sub(len as u32);
            if self.heard_left == 0 {
                self.release_heard();
            }
        }
        let mut at = 0;
        while let Some(ev) = ctx.next_event() {
            let t = (ev.timing() as usize).min(len);
            if t > at {
                self.engine.flush();
                if let [l, r, ..] = buffer.as_slice() {
                    self.render(&mut l[at..t], &mut r[at..t]);
                }
                at = t;
            }
            match ev {
                NoteEvent::NoteOn { key: Key::Number(note), velocity, .. } => self.engine.note_on(note, velocity),
                NoteEvent::NoteOff { key: Key::Number(note), .. } => self.engine.note_off(note),
                NoteEvent::MidiCC { cc: 64, value, .. } => self.engine.set_sustain(value >= 0.5),
                NoteEvent::MidiCC { cc: 1, value, .. } => self.engine.set_mod(value),
                NoteEvent::MidiChannelPressure { pressure, .. } => self.engine.set_pressure(pressure),
                NoteEvent::MidiCC { cc: 120 | 123, .. } => self.engine.all_off(),
                _ => {}
            }
        }
        self.engine.flush();
        if at < len
            && let [l, r, ..] = buffer.as_slice()
        {
            self.render(&mut l[at..], &mut r[at..]);
        }
        self.publish();
        ProcessStatus::KeepAlive
    }
}

impl ClapPlugin for ErosAcoustic {
    const CLAP_ID: &'static str = "org.erosstudio.eros-acoustic";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Eros Studio's physical-modelling acoustic instruments");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Instrument, ClapFeature::Synthesizer, ClapFeature::Stereo];
}

impl Vst3Plugin for ErosAcoustic {
    const VST3_CLASS_ID: [u8; 16] = *b"ErosStudioAcoust";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Synth];
}

#[cfg(not(feature = "linked"))]
nice_export_clap!(ErosAcoustic);
#[cfg(not(feature = "linked"))]
nice_export_vst3!(ErosAcoustic);
os_plugkit::linked_clap_entry!(ErosAcoustic);

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin() -> ErosAcoustic {
        let mut p = ErosAcoustic::default();
        p.engine.set_rate(44100.0);
        p
    }

    fn render_secs(p: &mut ErosAcoustic, secs: f32) -> (Vec<f32>, Vec<f32>) {
        let n = (secs * 44100.0) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        p.engine.flush();
        p.render(&mut l, &mut r);
        (l, r)
    }

    #[test]
    fn the_host_controls_move_the_patch_values_inside_their_ranges() {
        let params = AcousticParams {
            pick: FloatParam::new("p", 1.0, FloatRange::Linear { min: -1.0, max: 1.0 }),
            strum: FloatParam::new("s", -1.0, FloatRange::Linear { min: -1.0, max: 1.0 }),
            ..AcousticParams::default()
        };
        let patch = Patch::new(Instrument::Steel);
        let base = Base { instrument: patch.instrument, body: patch.body, v: patch.v };
        let mut out = Patch::new(Instrument::Nylon);
        params.apply(&base, &mut out);
        assert_eq!(out.instrument, Instrument::Steel);
        assert!(out.v[ac::PICK] > patch.v[ac::PICK] && out.v[ac::PICK] <= 0.5);
        assert_eq!(out.v[ac::STRUM], 0.0, "12 ms minus half of 60 ms stops at the lower end");
        assert_eq!(out.v[ac::DECAY], patch.v[ac::DECAY], "what the host did not move stays");
    }

    #[test]
    fn the_patch_is_saved_in_the_state_and_comes_back() {
        let p = plugin();
        p.shared.edit(|x| {
            *x = Patch::new(Instrument::Harp);
            x.v[ac::DECAY] = 0.9;
        });
        let saved = p.params.patch.read().unwrap().clone();
        assert!(saved.contains("instrument = harp"));
        let again = Shared::new(Arc::new(RwLock::new(saved)));
        again.load_state();
        assert_eq!(again.patch().instrument, Instrument::Harp);
        assert_eq!(again.patch().v[ac::DECAY], 0.9);
    }

    #[test]
    fn a_chord_sounds_through_the_plugin_and_the_strings_are_published() {
        let mut p = plugin();
        for n in [40u8, 47, 52, 56, 59, 64] {
            p.engine.note_on(n, 0.8);
        }
        let (l, r) = render_secs(&mut p, 0.5);
        assert!(l.iter().chain(&r).all(|x| x.is_finite()));
        let e: f32 = l.iter().map(|x| x * x).sum();
        assert!(e > 0.01, "it must sound");
        p.publish();
        assert_eq!(p.shared.string_count(), 6);
        assert!((0..6).filter(|i| p.shared.string(*i).0 > 0.0).count() >= 5);
    }
}
