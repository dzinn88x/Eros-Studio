// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Drum: a drum synthesizer as a VST3 / CLAP plugin (nice-plug). No samples: the sound is `os_dsp::drumsynth`. Pad n
//! plays on key 36 + n (a melodic 808 also on the keys above the pads); the host automates the master gain and each pad's
//! volume and pan; the sounds themselves (`.edrum`) are the kit saved in the plugin's state. A recording can be turned into a
//! sound ([`Shared::load_audio`]), and the kit can go to Eros DrumPad as samples ([`Shared::export_to_drumpad`]).

#[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
pub mod editor;

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use nice_plug::midi::Key;
use nice_plug::prelude::*;
use os_dsp::drumsynth::{analyze, render_sound, DrumKit, DrumSynth, Patch, BASE_NOTE, OUTS, PADS, PAN, VOL};

pub const NAME_SHOWN: &str = "Eros Drum";

#[derive(Params)]
pub struct PadParams {
    #[id = "vol"]
    pub volume: FloatParam,
    #[id = "pan"]
    pub pan: FloatParam,
}

impl Default for PadParams {
    fn default() -> PadParams {
        PadParams {
            volume: FloatParam::new("Volume", 0.9, FloatRange::Linear { min: 0.0, max: 1.5 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0))),
            pan: FloatParam::new("Pan", 0.0, FloatRange::Linear { min: -1.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{:+.0}", v * 100.0))),
        }
    }
}

#[derive(Params)]
pub struct DrumParams {
    #[id = "gain"]
    pub gain: FloatParam,
    #[nested(array, group = "Pad")]
    pub pads: [PadParams; PADS],
    /// The kit as `.edrumkit` text.
    #[persist = "kit"]
    pub kit: Arc<RwLock<String>>,
}

impl Default for DrumParams {
    fn default() -> DrumParams {
        DrumParams {
            gain: FloatParam::new("Master gain", 0.8, FloatRange::Linear { min: 0.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0))),
            pads: std::array::from_fn(|_| PadParams::default()),
            kit: Arc::new(RwLock::new(String::new())),
        }
    }
}

impl DrumParams {
    /// Writes the host's pad controls into the kit (nothing is allocated).
    pub fn fill(&self, kit: &mut DrumKit) -> f32 {
        for (p, ctl) in kit.pads.iter_mut().zip(&self.pads) {
            p.v[VOL] = ctl.volume.value();
            p.v[PAN] = ctl.pan.value();
        }
        self.gain.value()
    }
}

/// What the editor and the audio thread share: the kit, a mailbox that hands a copy over without a lock the audio thread would
/// wait for, the pads the editor pressed, and which pads sound.
pub struct Shared {
    kit: Mutex<DrumKit>,
    mailbox: Mutex<Box<DrumKit>>,
    dirty: AtomicBool,
    text: Arc<RwLock<String>>,
    pads_on: AtomicU16,
    lit: AtomicU16,
    cpu: AtomicU32,
}

impl Shared {
    pub fn new(text: Arc<RwLock<String>>) -> Shared {
        Shared {
            kit: Mutex::new(DrumKit::factory()),
            mailbox: Mutex::new(Box::default()),
            dirty: AtomicBool::new(true),
            text,
            pads_on: AtomicU16::new(0),
            lit: AtomicU16::new(0),
            cpu: AtomicU32::new(0),
        }
    }

    pub fn snapshot(&self) -> DrumKit {
        self.kit.lock().map(|k| k.clone()).unwrap_or_default()
    }

    fn publish(&self, k: &DrumKit) {
        if let Ok(mut t) = self.text.write() {
            *t = k.to_text();
        }
        if let Ok(mut mb) = self.mailbox.lock() {
            **mb = k.clone();
        }
        self.dirty.store(true, Ordering::Release);
    }

    /// Changes the kit (`f` edits it) and hands it to the audio thread.
    pub fn edit(&self, f: impl FnOnce(&mut DrumKit)) {
        if let Ok(mut k) = self.kit.lock() {
            f(&mut k);
            for p in k.pads.iter_mut() {
                p.clamp();
            }
            self.publish(&k);
        }
    }

    pub fn set_patch(&self, pad: usize, patch: Patch) {
        if pad < PADS {
            self.edit(|k| k.pads[pad] = patch);
        }
    }

    /// Replaces the kit with `.edrumkit` text of the synth kind; the count of lines that were not understood comes back.
    pub fn set_kit_text(&self, text: &str) -> Result<usize, String> {
        let (kit, skipped) = DrumKit::from_text(text).ok_or("not an Eros Drum kit (a kit of samples is for Eros DrumPad)")?;
        self.edit(|k| *k = kit);
        Ok(skipped)
    }

    fn load_text(&self) {
        let text = self.text.read().map(|t| t.clone()).unwrap_or_default();
        if !text.trim().is_empty() {
            let _ = self.set_kit_text(&text);
        }
    }

    /// Turns the recording at `path` into a sound for pad `pad` (`.edrum`: the file itself is not kept). Decoding and analysis
    /// run on the calling thread, which is never the audio thread. Returns the sound.
    pub fn load_audio(&self, pad: usize, path: &Path) -> Result<Patch, String> {
        if pad >= PADS {
            return Err("no such pad".into());
        }
        let patch = patch_from_file(path)?;
        let (vol, pan) = self.kit.lock().map(|k| (k.pads[pad].v[VOL], k.pads[pad].v[PAN])).unwrap_or((0.9, 0.0));
        let mut p = patch.clone();
        p.v[VOL] = vol;
        p.v[PAN] = pan;
        self.set_patch(pad, p);
        Ok(patch)
    }

    /// Eros DrumPad's kit for this one: every pad rendered to a WAV in `dir` and a `.edrumkit` of samples that names them
    /// (a hat's group cuts the other hat). Returns the kit file's path.
    pub fn export_to_drumpad(&self, dir: &Path, rate: u32) -> Result<PathBuf, String> {
        let kit = self.snapshot();
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut pad_kit = os_dsp::drumpad::Kit { name: kit.name.clone(), ..Default::default() };
        for (i, p) in kit.pads.iter().enumerate() {
            let (l, r) = render_sound(p, rate as f32);
            let mut inter = Vec::with_capacity(l.len() * 2);
            for (a, b) in l.iter().zip(&r) {
                inter.push(*a);
                inter.push(*b);
            }
            let file: String = p.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
            let path = dir.join(format!("{:02} {file}.wav", i + 1));
            let mut f = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            os_engine::wav::write_f32_stereo(&mut f, rate, &inter).map_err(|e| e.to_string())?;
            let dp = &mut pad_kit.pads[i];
            dp.name = p.name.clone();
            dp.path = path.to_string_lossy().into_owned();
            dp.clip = Some(Arc::new(os_dsp::drumpad::Clip { rate, left: l, right: r }));
            dp.group = p.choke;
            dp.cut_by = p.choke;
            dp.out = p.out;
        }
        let file = dir.join(format!("{}.edrumkit", if kit.name.is_empty() { "Eros Drum kit" } else { kit.name.as_str() }));
        std::fs::write(&file, pad_kit.to_text()).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(file)
    }

    pub fn press(&self, pad: usize) {
        if pad < PADS {
            self.pads_on.fetch_or(1 << pad, Ordering::AcqRel);
        }
    }

    /// Bit n: pad n sounds.
    pub fn lit(&self) -> u16 {
        self.lit.load(Ordering::Relaxed)
    }

    pub fn cpu(&self) -> f32 {
        f32::from_bits(self.cpu.load(Ordering::Relaxed))
    }

    fn deliver(&self, engine: &mut DrumSynth) {
        if !self.dirty.swap(false, Ordering::Acquire) {
            return;
        }
        match self.mailbox.try_lock() {
            Ok(mut mb) => engine.swap_kit(&mut mb),
            Err(_) => self.dirty.store(true, Ordering::Release),
        }
    }

    fn keys(&self, engine: &mut DrumSynth) {
        let on = self.pads_on.swap(0, Ordering::AcqRel);
        for n in 0..PADS {
            if on >> n & 1 == 1 {
                engine.note_on(BASE_NOTE + n as u8, 0.9);
            }
        }
    }

    fn meter(&self, engine: &DrumSynth, took: f32) {
        let bits = (0..PADS).filter(|p| engine.playing(*p)).fold(0u16, |b, p| b | 1 << p);
        self.lit.store(bits, Ordering::Relaxed);
        let old = self.cpu();
        self.cpu.store((old * 0.9 + took.clamp(0.0, 1.0) * 0.1).to_bits(), Ordering::Relaxed);
    }
}

/// A sound made from the recording at `path` (named after the file).
pub fn patch_from_file(path: &Path) -> Result<Patch, String> {
    let s = os_engine::sample::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(analyze(&s.left, &s.right, s.rate, &name))
}

pub struct ErosDrum {
    params: Arc<DrumParams>,
    shared: Arc<Shared>,
    engine: DrumSynth,
    rate: f32,
}

impl Default for ErosDrum {
    fn default() -> ErosDrum {
        let params = Arc::new(DrumParams::default());
        let shared = Arc::new(Shared::new(params.kit.clone()));
        ErosDrum { params, shared, engine: DrumSynth::new(44100.0), rate: 44100.0 }
    }
}

const AUX_NAMES: [&str; OUTS - 1] = ["Out 2", "Out 3", "Out 4", "Out 5", "Out 6", "Out 7", "Out 8"];

impl Plugin for ErosDrum {
    const NAME: &'static str = NAME_SHOWN;
    const VENDOR: &'static str = "Eros Studio";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_input_channels: None,
        main_output_channels: NonZeroU32::new(2),
        aux_output_ports: &[new_nonzero_u32(2); OUTS - 1],
        names: PortNames { aux_outputs: &AUX_NAMES, ..PortNames::const_default() },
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
        self.shared.load_text();
        self.shared.deliver(&mut self.engine);
        true
    }

    fn reset(&mut self) {
        self.engine.all_off();
    }

    fn process(&mut self, buffer: &mut Buffer, aux: &mut AuxiliaryBuffers, ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let started = std::time::Instant::now();
        let len = buffer.samples();
        for ch in buffer.as_slice().iter_mut() {
            ch.fill(0.0);
        }
        for b in aux.outputs.iter_mut() {
            for ch in b.as_slice().iter_mut() {
                ch.fill(0.0);
            }
        }
        self.shared.deliver(&mut self.engine);
        self.shared.keys(&mut self.engine);
        let params = self.params.clone();
        let gain = params.fill(self.engine.kit_mut());
        let mut at = 0;
        while let Some(ev) = ctx.next_event() {
            let t = (ev.timing() as usize).min(len);
            if t > at {
                render(&mut self.engine, buffer, aux, at, t, gain);
                at = t;
            }
            match ev {
                NoteEvent::NoteOn { key: Key::Number(note), velocity, .. } => self.engine.note_on(note, velocity),
                NoteEvent::MidiCC { cc: 120 | 123, .. } => self.engine.all_off(),
                _ => {}
            }
        }
        if at < len {
            render(&mut self.engine, buffer, aux, at, len, gain);
        }
        self.shared.meter(&self.engine, started.elapsed().as_secs_f32() / (len as f32 / self.rate).max(1e-6));
        if self.engine.active_voices() > 0 { ProcessStatus::KeepAlive } else { ProcessStatus::Normal }
    }
}

/// Renders frames `a..b` into the main output and the auxiliary ones, times the master gain.
fn render(engine: &mut DrumSynth, buffer: &mut Buffer, aux: &mut AuxiliaryBuffers, a: usize, b: usize, gain: f32) {
    {
        let mut outs: [&mut [f32]; 2 * OUTS] = std::array::from_fn(|_| &mut [][..]);
        let mut n = 0;
        for ch in buffer.as_slice().iter_mut().take(2) {
            outs[n] = &mut ch[a..b];
            n += 1;
        }
        for bus in aux.outputs.iter_mut().take(OUTS - 1) {
            for ch in bus.as_slice().iter_mut().take(2) {
                outs[n] = &mut ch[a..b];
                n += 1;
            }
        }
        engine.render(&mut outs[..n]);
        for o in outs[..n].iter_mut() {
            for v in o.iter_mut() {
                *v *= gain;
            }
        }
    }
}

impl ClapPlugin for ErosDrum {
    const CLAP_ID: &'static str = "org.erosstudio.eros-drum";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Eros Studio's drum synthesizer");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Instrument, ClapFeature::Drum, ClapFeature::Synthesizer, ClapFeature::Stereo];
}

impl Vst3Plugin for ErosDrum {
    const VST3_CLASS_ID: [u8; 16] = *b"ErosStudioDrumSy";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Drum, Vst3SubCategory::Synth];
}

#[cfg(not(feature = "linked"))]
nice_export_clap!(ErosDrum);
#[cfg(not(feature = "linked"))]
nice_export_vst3!(ErosDrum);
os_plugkit::linked_clap_entry!(ErosDrum);

#[cfg(test)]
mod tests {
    use super::*;
    use os_dsp::drumsynth::{Category, DECAY};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("eros-drum-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn shared() -> (Shared, Arc<RwLock<String>>) {
        let text = Arc::new(RwLock::new(String::new()));
        (Shared::new(text.clone()), text)
    }

    #[test]
    fn the_defaults_fill_the_factory_kit_and_there_is_a_control_for_every_pad() {
        let p = DrumParams::default();
        let mut k = DrumKit::factory();
        let g = p.fill(&mut k);
        assert!((g - 0.8).abs() < 1e-6 && (k.pads[0].v[VOL] - 0.9).abs() < 1e-6);
        assert_eq!(p.param_map().len(), 1 + 2 * PADS);
    }

    #[test]
    fn pads_pressed_play_and_a_kit_edit_reaches_the_audio_thread_and_the_saved_state() {
        let (shared, text) = shared();
        let mut engine = DrumSynth::new(48000.0);
        shared.deliver(&mut engine);
        shared.press(2);
        shared.keys(&mut engine);
        shared.meter(&engine, 0.01);
        assert_eq!(shared.lit(), 1 << 2);
        shared.edit(|k| k.pads[2].v[DECAY] = 0.77);
        shared.deliver(&mut engine);
        assert!((engine.kit().pads[2].v[DECAY] - 0.77).abs() < 1e-6);
        assert!(text.read().unwrap().contains("kind = synth"));
        let again = Shared::new(text.clone());
        again.load_text();
        assert!((again.snapshot().pads[2].v[DECAY] - 0.77).abs() < 1e-6);
        assert!(again.set_kit_text("format = 1\nname = samples\n").is_err());
    }

    #[test]
    fn a_recording_becomes_a_sound_in_the_pad_keeping_its_volume_and_pan() {
        let d = tmp("audio");
        // A hi-hat rendered by the engine, saved as a WAV, then loaded as if it were a recording.
        let (l, r) = render_sound(&Patch::new(Category::HiHat), 48000.0);
        let inter: Vec<f32> = l.iter().zip(&r).flat_map(|(a, b)| [*a, *b]).collect();
        let path = d.join("my hat.wav");
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(&path).unwrap(), 48000, &inter).unwrap();
        let (shared, _) = shared();
        shared.edit(|k| {
            k.pads[6].v[VOL] = 0.5;
            k.pads[6].v[PAN] = -0.3;
        });
        let p = shared.load_audio(6, &path).unwrap();
        assert_eq!((p.category, p.name.as_str()), (Category::HiHat, "my hat"));
        let now = shared.snapshot().pads[6].clone();
        assert_eq!((now.name.as_str(), now.v[VOL], now.v[PAN]), ("my hat", 0.5, -0.3));
        assert!(shared.load_audio(99, &path).is_err() && shared.load_audio(0, &d.join("nope.wav")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_kit_goes_to_eros_drumpad_as_wavs_and_a_kit_of_samples() {
        let d = tmp("export");
        let (shared, _) = shared();
        shared.edit(|k| k.name = "Trap".into());
        let file = shared.export_to_drumpad(&d.join("kit"), 44100).unwrap();
        assert!(file.ends_with("Trap.edrumkit"));
        let wavs = std::fs::read_dir(d.join("kit")).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "wav")).count();
        assert_eq!(wavs, PADS);
        let (kit, skipped) = os_dsp::drumpad::Kit::from_text(&std::fs::read_to_string(&file).unwrap());
        assert_eq!(skipped, 0);
        assert!(kit.pads[0].path.ends_with("01 Kick.wav"));
        assert_eq!((kit.pads[4].group, kit.pads[4].cut_by), (1, 1), "the hats cut each other");
        assert_eq!(kit.pads[0].group, 0);
        // The samples load in Eros DrumPad's own plugin code.
        let clip = os_engine::sample::load(Path::new(&kit.pads[2].path)).unwrap();
        assert!(clip.left.len() > 1000);
        let _ = std::fs::remove_dir_all(&d);
    }
}
