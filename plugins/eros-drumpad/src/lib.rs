// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros DrumPad: Eros Studio's 16-pad drum rack as a VST3 / CLAP plugin (nice-plug). The sound is `os_dsp::drumpad`;
//! pad `n` plays on key 36 + n - 1 (C2..D#3 in the usual numbering, C3..D#4 in FL's). The host automates each pad's
//! volume, pan and pitch; the rest of a pad (sample, start / end, fades, ADSR, filter, reverse, choke, note repeat,
//! output) is the kit, saved in the plugin's state as `.edrumkit` text with the samples' paths. Pads can go to seven more
//! stereo outputs (multi-out).

#[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
pub mod editor;

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use nice_plug::midi::Key;
use nice_plug::prelude::*;
use os_dsp::drumpad::{Clip, DrumPad, Kit, BASE_NOTE, OUTS, PADS};
use os_dsp::rack::{BassRack, BassTab, Session, MAX_TABS};

pub const NAME_SHOWN: &str = "Eros DrumPad";

#[derive(Params)]
pub struct PadParams {
    #[id = "vol"]
    pub volume: FloatParam,
    #[id = "pan"]
    pub pan: FloatParam,
    #[id = "pitch"]
    pub pitch: FloatParam,
}

impl Default for PadParams {
    fn default() -> PadParams {
        PadParams {
            volume: FloatParam::new("Volume", 0.8, FloatRange::Linear { min: 0.0, max: 1.5 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0))),
            pan: FloatParam::new("Pan", 0.0, FloatRange::Linear { min: -1.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{:+.0}", v * 100.0))),
            pitch: FloatParam::new("Pitch", 0.0, FloatRange::Linear { min: -24.0, max: 24.0 }).with_step_size(0.1).with_unit(" st"),
        }
    }
}

#[derive(Params)]
pub struct DrumParams {
    #[id = "gain"]
    pub gain: FloatParam,
    #[nested(array, group = "Pad")]
    pub pads: [PadParams; PADS],
    /// The kit as `.edrumkit` text (empty: no samples yet).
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

/// A sound from disk as a pad plays it.
pub fn load_clip(path: &str) -> Result<Arc<Clip>, String> {
    let s = os_engine::sample::load(Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
    Ok(Arc::new(Clip { rate: s.rate, left: s.left, right: s.right }))
}

/// What the editor and the audio thread share: the editor's kit, a mailbox that hands a copy over without a lock the audio
/// thread would wait for, the keys the editor's pads pressed, and what each pad is doing for the pads' lights.
pub struct Shared {
    kit: Mutex<Kit>,
    mailbox: Mutex<Box<Kit>>,
    dirty: AtomicBool,
    /// The bass tabs, the same way.
    tabs: Mutex<Vec<BassTab>>,
    tabs_mailbox: Mutex<Vec<BassTab>>,
    tabs_dirty: AtomicBool,
    /// The tab the editor's pads play: 0 is the drums, n the bass tab n.
    cur_tab: AtomicUsize,
    text: Arc<RwLock<String>>,
    /// Pads the editor pressed / released since the audio thread looked (bit n: pad n).
    pads_on: AtomicU16,
    pads_off: AtomicU16,
    /// Bit n: pad n has a voice playing.
    lit: AtomicU16,
    cpu: AtomicU32,
}

impl Shared {
    fn new(text: Arc<RwLock<String>>) -> Shared {
        Shared {
            kit: Mutex::new(Kit::default()),
            mailbox: Mutex::new(Box::default()),
            dirty: AtomicBool::new(false),
            tabs: Mutex::new(Vec::new()),
            tabs_mailbox: Mutex::new(Vec::new()),
            tabs_dirty: AtomicBool::new(false),
            cur_tab: AtomicUsize::new(0),
            text,
            pads_on: AtomicU16::new(0),
            pads_off: AtomicU16::new(0),
            lit: AtomicU16::new(0),
            cpu: AtomicU32::new(0),
        }
    }

    /// The kit as it is now (the samples are shared, not copied).
    pub fn snapshot(&self) -> Kit {
        self.kit.lock().map(|k| k.clone()).unwrap_or_default()
    }

    /// The bass tabs as they are now.
    pub fn tabs(&self) -> Vec<BassTab> {
        self.tabs.lock().map(|t| t.clone()).unwrap_or_default()
    }

    /// The whole session (kit and tabs) as `.drumsession` text.
    pub fn session_text(&self) -> String {
        Session { kit: self.snapshot(), tabs: self.tabs() }.to_text()
    }

    fn save_text(&self, kit: &Kit) {
        let text = Session { kit: kit.clone(), tabs: self.tabs() }.to_text();
        if let Ok(mut t) = self.text.write() {
            *t = text;
        }
    }

    fn publish(&self, k: &Kit) {
        self.save_text(k);
        if let Ok(mut mb) = self.mailbox.lock() {
            **mb = k.clone();
        }
        self.dirty.store(true, Ordering::Release);
    }

    /// Changes the kit (`f` edits it) and hands it to the audio thread.
    pub fn edit(&self, f: impl FnOnce(&mut Kit)) {
        if let Ok(mut k) = self.kit.lock() {
            f(&mut k);
            k.clamp();
            self.publish(&k);
        }
    }

    /// Changes the bass tabs (`f` edits the list; at most [`MAX_TABS`] stay) and hands them to the audio thread.
    pub fn edit_tabs(&self, f: impl FnOnce(&mut Vec<BassTab>)) {
        if let Ok(mut t) = self.tabs.lock() {
            f(&mut t);
            t.truncate(MAX_TABS);
            for tab in t.iter_mut() {
                tab.root = tab.root.min(127);
                tab.scale_root %= 12;
            }
            if let Ok(mut mb) = self.tabs_mailbox.lock() {
                mb.clone_from(&t);
            }
            self.tabs_dirty.store(true, Ordering::Release);
        }
        let kit = self.snapshot();
        self.save_text(&kit);
    }

    /// Loads the sound of `path` into pad `pad` (on this thread: call it from the editor or the loading code, never the
    /// audio thread). The pad is named after the file when it had no name.
    pub fn load_pad(&self, pad: usize, path: &str) -> Result<(), String> {
        if pad >= PADS {
            return Err("no such pad".into());
        }
        let clip = load_clip(path)?;
        self.edit(|k| {
            let p = &mut k.pads[pad];
            p.clip = Some(clip);
            p.path = path.into();
            if p.name.is_empty() {
                p.name = Path::new(path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            }
        });
        Ok(())
    }

    /// Replaces the whole kit (`.edrumkit` text); the samples named in it are loaded. The pads whose file cannot be read are
    /// listed in the error (the rest of the kit is in).
    pub fn set_kit_text(&self, text: &str) -> Result<(), String> {
        let (session, _) = Session::from_text(text);
        self.set_session(session, false)
    }

    /// Replaces the kit and the tabs (`.drumsession` text).
    pub fn set_session_text(&self, text: &str) -> Result<(), String> {
        let (session, _) = Session::from_text(text);
        self.set_session(session, true)
    }

    fn set_session(&self, session: Session, tabs: bool) -> Result<(), String> {
        let mut kit = session.kit;
        if tabs {
            self.edit_tabs(|t| *t = session.tabs);
        }
        let mut missing = Vec::new();
        for (i, p) in kit.pads.iter_mut().enumerate() {
            if p.path.is_empty() {
                continue;
            }
            match load_clip(&p.path) {
                Ok(c) => p.clip = Some(c),
                Err(e) => missing.push(format!("pad {}: {e}", i + 1)),
            }
        }
        if let Ok(mut cur) = self.kit.lock() {
            *cur = kit;
            self.publish(&cur);
        }
        if missing.is_empty() { Ok(()) } else { Err(missing.join("; ")) }
    }

    /// Takes the kit from the saved text.
    fn load_text(&self) {
        let text = self.text.read().map(|t| t.clone()).unwrap_or_default();
        if !text.trim().is_empty() {
            let _ = self.set_session_text(&text);
        }
    }

    /// The editor's pad goes down / up.
    pub fn press(&self, pad: usize) {
        if pad < PADS {
            self.pads_off.fetch_and(!(1 << pad), Ordering::AcqRel);
            self.pads_on.fetch_or(1 << pad, Ordering::AcqRel);
        }
    }

    pub fn release(&self, pad: usize) {
        if pad < PADS {
            self.pads_off.fetch_or(1 << pad, Ordering::AcqRel);
        }
    }

    /// Which tab the editor's pads play from now on (0: drums, n: bass tab n).
    pub fn set_tab(&self, tab: usize) {
        self.cur_tab.store(tab, Ordering::Relaxed);
    }

    /// Bit n: pad n has a voice playing.
    pub fn lit(&self) -> u16 {
        self.lit.load(Ordering::Relaxed)
    }

    pub fn cpu(&self) -> f32 {
        f32::from_bits(self.cpu.load(Ordering::Relaxed))
    }

    fn deliver(&self, engine: &mut DrumPad) {
        if !self.dirty.swap(false, Ordering::Acquire) {
            return;
        }
        match self.mailbox.try_lock() {
            Ok(mut mb) => engine.swap_kit(&mut mb),
            Err(_) => self.dirty.store(true, Ordering::Release),
        }
    }

    fn deliver_tabs(&self, rack: &mut BassRack) {
        if !self.tabs_dirty.swap(false, Ordering::Acquire) {
            return;
        }
        match self.tabs_mailbox.try_lock() {
            Ok(mut mb) => rack.swap_tabs(&mut mb),
            Err(_) => self.tabs_dirty.store(true, Ordering::Release),
        }
    }

    fn keys(&self, engine: &mut DrumPad, rack: &mut BassRack) {
        let (on, off) = (self.pads_on.swap(0, Ordering::AcqRel), self.pads_off.swap(0, Ordering::AcqRel));
        let tab = self.cur_tab.load(Ordering::Relaxed);
        for n in 0..PADS {
            let key = BASE_NOTE + n as u8;
            if on >> n & 1 == 1 {
                match tab {
                    0 => engine.note_on(key, 0.9),
                    t => rack.note_on(t - 1, key, 0.9),
                }
            }
            if off >> n & 1 == 1 {
                match tab {
                    0 => engine.note_off(key),
                    t => rack.note_off(t - 1, key),
                }
            }
        }
    }

    fn meter(&self, engine: &DrumPad, took: f32) {
        let mut bits = 0u16;
        for pad in 0..PADS {
            if engine.playing(pad) > 0 {
                bits |= 1 << pad;
            }
        }
        self.lit.store(bits, Ordering::Relaxed);
        let old = self.cpu();
        self.cpu.store((old * 0.9 + took.clamp(0.0, 1.0) * 0.1).to_bits(), Ordering::Relaxed);
    }
}

impl DrumParams {
    /// Writes the host's pad controls into the engine's kit (nothing is allocated).
    pub fn fill(&self, kit: &mut Kit, gain: &mut f32) {
        *gain = self.gain.value();
        for (p, ctl) in kit.pads.iter_mut().zip(&self.pads) {
            p.volume = ctl.volume.value();
            p.pan = ctl.pan.value();
            p.pitch = ctl.pitch.value();
        }
    }
}

pub struct ErosDrumPad {
    params: Arc<DrumParams>,
    shared: Arc<Shared>,
    engine: DrumPad,
    rack: BassRack,
    rate: f32,
}

impl Default for ErosDrumPad {
    fn default() -> ErosDrumPad {
        let params = Arc::new(DrumParams::default());
        let shared = Arc::new(Shared::new(params.kit.clone()));
        ErosDrumPad { params, shared, engine: DrumPad::new(44100.0), rack: BassRack::new(44100.0), rate: 44100.0 }
    }
}

const AUX_NAMES: [&str; OUTS - 1] = ["Out 2", "Out 3", "Out 4", "Out 5", "Out 6", "Out 7", "Out 8"];

impl Plugin for ErosDrumPad {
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
        self.rack.set_rate(config.sample_rate);
        // The state the host restored names the samples; they are read here, not while playing.
        self.shared.load_text();
        self.shared.deliver(&mut self.engine);
        self.shared.deliver_tabs(&mut self.rack);
        true
    }

    fn reset(&mut self) {
        self.engine.all_off();
        self.rack.all_off();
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
        self.shared.deliver_tabs(&mut self.rack);
        self.shared.keys(&mut self.engine, &mut self.rack);
        let params = self.params.clone();
        let mut gain = 0.0;
        {
            let kit = self.engine.kit_mut();
            params.fill(kit, &mut gain);
        }
        self.engine.gain = gain;
        if let Some(t) = ctx.transport().tempo {
            self.engine.set_tempo(t as f32);
        }
        let mut at = 0;
        while let Some(ev) = ctx.next_event() {
            let t = (ev.timing() as usize).min(len);
            if t > at {
                render(&mut self.engine, &mut self.rack, buffer, aux, at, t);
                at = t;
            }
            match ev {
                // MIDI channel 1 plays the drums, channel 2 the first bass tab, and so on.
                NoteEvent::NoteOn { key: Key::Number(note), velocity, channel, .. } => match channel.number().unwrap_or(0) {
                    0 => self.engine.note_on(note, velocity),
                    c => self.rack.note_on(c as usize - 1, note, velocity),
                },
                NoteEvent::NoteOff { key: Key::Number(note), channel, .. } => match channel.number().unwrap_or(0) {
                    0 => self.engine.note_off(note),
                    c => self.rack.note_off(c as usize - 1, note),
                },
                NoteEvent::MidiCC { cc: 120 | 123, .. } => {
                    self.engine.all_off();
                    self.rack.all_off();
                }
                _ => {}
            }
        }
        if at < len {
            render(&mut self.engine, &mut self.rack, buffer, aux, at, len);
        }
        self.shared.meter(&self.engine, started.elapsed().as_secs_f32() / (len as f32 / self.rate).max(1e-6));
        if self.engine.active_voices() > 0 || self.rack.active() { ProcessStatus::KeepAlive } else { ProcessStatus::Normal }
    }
}

/// Renders frames `a..b` into the main output and the auxiliary ones.
fn render(engine: &mut DrumPad, rack: &mut BassRack, buffer: &mut Buffer, aux: &mut AuxiliaryBuffers, a: usize, b: usize) {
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
    if let [l, r, ..] = buffer.as_slice() {
        rack.render(&mut l[a..b], &mut r[a..b]);
    }
}

impl ClapPlugin for ErosDrumPad {
    const CLAP_ID: &'static str = "org.erosstudio.eros-drumpad";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Eros Studio's 16-pad drum rack");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Instrument, ClapFeature::Drum, ClapFeature::Sampler, ClapFeature::Stereo];
}

impl Vst3Plugin for ErosDrumPad {
    const VST3_CLASS_ID: [u8; 16] = *b"ErosStudioDrumPd";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Drum, Vst3SubCategory::Sampler];
}

#[cfg(not(feature = "linked"))]
nice_export_clap!(ErosDrumPad);
#[cfg(not(feature = "linked"))]
nice_export_vst3!(ErosDrumPad);
os_plugkit::linked_clap_entry!(ErosDrumPad);

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV of a sine at `hz`.
    fn wav(dir: &Path, name: &str, hz: f32) -> String {
        let x: Vec<f32> = (0..24000).flat_map(|i| { let v = (std::f32::consts::TAU * hz * i as f32 / 48000.0).sin() * 0.5; [v, v] }).collect();
        let path = dir.join(name);
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(&path).unwrap(), 48000, &x).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("eros-drumpad-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_defaults_fill_a_default_kit() {
        let p = DrumParams::default();
        let mut k = Kit::default();
        let mut g = 0.0;
        p.fill(&mut k, &mut g);
        assert_eq!(k, Kit::default());
        assert!((g - 0.8).abs() < 1e-6);
        assert_eq!(p.param_map().len(), 1 + 3 * PADS, "a gain and three controls for each pad");
    }

    #[test]
    fn a_loaded_sample_reaches_the_audio_thread_and_the_saved_text_and_comes_back() {
        let d = tmp("load");
        let (a, b) = (wav(&d, "kick.wav", 80.0), wav(&d, "snare.wav", 300.0));
        let params = DrumParams::default();
        let shared = Shared::new(params.kit.clone());
        shared.load_pad(0, &a).unwrap();
        shared.load_pad(1, &b).unwrap();
        assert!(shared.load_pad(2, "/no/such.wav").is_err() && shared.load_pad(99, &a).is_err());
        shared.edit(|k| k.pads[1].reverse = true);
        let mut engine = DrumPad::new(48000.0);
        shared.deliver(&mut engine);
        engine.note_on(BASE_NOTE, 1.0);
        engine.note_on(BASE_NOTE + 1, 1.0);
        assert_eq!(engine.active_voices(), 2);
        let text = params.kit.read().unwrap().clone();
        assert!(text.contains("kick.wav") && text.contains("reverse = true") && text.contains("name = kick"));
        // A restored state loads the same sounds again.
        let again = Shared::new(params.kit.clone());
        again.load_text();
        let k = again.snapshot();
        assert_eq!(k.pads[0].clip.as_ref().map(|c| c.frames()), Some(24000));
        assert!(k.pads[1].reverse && k.pads[2].clip.is_none());
        // A kit with a missing file is in, minus that pad, and the error says which.
        let e = again.set_kit_text("pad 1 sample = /gone.wav\npad 2 sample = /gone2.wav\n").unwrap_err();
        assert!(e.contains("pad 1") && e.contains("pad 2"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pads_pressed_in_the_editor_play_and_the_lights_follow() {
        let d = tmp("pads");
        let a = wav(&d, "kick.wav", 80.0);
        let shared = Shared::new(Arc::new(RwLock::new(String::new())));
        shared.load_pad(3, &a).unwrap();
        let mut engine = DrumPad::new(48000.0);
        let mut rack = BassRack::new(48000.0);
        shared.deliver(&mut engine);
        shared.press(3);
        shared.press(9);
        shared.keys(&mut engine, &mut rack);
        shared.meter(&engine, 0.01);
        assert_eq!(shared.lit(), 1 << 3, "only pad 4 has a sound");
        shared.release(3);
        shared.keys(&mut engine, &mut rack);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn bass_tabs_play_from_the_editor_pads_and_come_back_with_the_saved_state() {
        let text = Arc::new(RwLock::new(String::new()));
        let shared = Shared::new(text.clone());
        let patch = os_dsp::bass::factory().into_iter().next().unwrap();
        shared.edit_tabs(|t| {
            let mut tab = BassTab::new(patch.clone());
            tab.root = 30;
            t.push(tab);
        });
        let (mut engine, mut rack) = (DrumPad::new(48000.0), BassRack::new(48000.0));
        shared.deliver_tabs(&mut rack);
        assert_eq!(rack.tabs().len(), 1);
        shared.set_tab(1);
        shared.press(4);
        shared.keys(&mut engine, &mut rack);
        assert_eq!(engine.active_voices(), 0, "the pad played the bass tab, not the drums");
        assert!(rack.active());
        let (mut l, mut r) = (vec![0.0; 4800], vec![0.0; 4800]);
        rack.render(&mut l, &mut r);
        assert!(l.iter().any(|v| v.abs() > 0.01));
        // The state the host saves holds the tabs, and a new instance gets them back.
        let saved = text.read().unwrap().clone();
        assert!(saved.contains("[tab]") && saved.contains("root = 30"));
        let again = Shared::new(Arc::new(RwLock::new(saved)));
        again.load_text();
        assert_eq!(again.tabs()[0].root, 30);
        assert_eq!(again.tabs()[0].patch, patch);
        // A kit loaded alone leaves the tabs as they are; a session replaces them.
        again.set_kit_text("name = Solo\n").unwrap();
        assert_eq!(again.tabs().len(), 1);
        again.set_session_text("name = Solo\n[tab]\nroot = 40\n[patch]\nname = x\n").unwrap();
        assert_eq!(again.tabs()[0].root, 40);
        again.edit_tabs(|t| t.resize(9, BassTab::new(patch.clone())));
        assert_eq!(again.tabs().len(), MAX_TABS);
    }
}
