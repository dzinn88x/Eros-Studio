// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Chopper: Eros Studio's sampler and slicer as a VST3 / CLAP plugin (nice-plug). The sound is `os_dsp::chopper`:
//! Classic plays the sample up and down the keyboard, One-Shot plays it whole from any key, Slice puts each slice on a
//! key from C2 (MIDI 36). The host automates the volume, pan, pitch, cutoff and the master gain; the rest (sample,
//! start / end, loop, fades, ADSR, filter, slices, ...) is the saved `.echop` text, kept in the plugin's state with the
//! sample's path. The editor re-times the sound (tempo fit, pitch shift keeping the length), compiles it to `.eaudio` and
//! writes its slices as a MIDI file to drop on a pattern (there is no channel to the host's Piano Roll).

#[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
pub mod editor;

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use nice_plug::midi::Key;
use nice_plug::prelude::*;
use os_dsp::chopper::{self, Chop, Chopper, Mode, VOICES};
use os_dsp::drumpad::Clip;

pub const NAME_SHOWN: &str = "Eros Chopper";

#[derive(Params)]
pub struct ChopParams {
    #[id = "gain"]
    pub gain: FloatParam,
    #[id = "vol"]
    pub volume: FloatParam,
    #[id = "pan"]
    pub pan: FloatParam,
    #[id = "pitch"]
    pub pitch: FloatParam,
    #[id = "cutoff"]
    pub cutoff: FloatParam,
    /// The setting as `.echop` text (empty: no sample yet).
    #[persist = "chop"]
    pub chop: Arc<RwLock<String>>,
}

impl Default for ChopParams {
    fn default() -> ChopParams {
        let pct = || Arc::new(|v: f32| format!("{:.0} %", v * 100.0)) as Arc<dyn Fn(f32) -> String + Send + Sync>;
        ChopParams {
            gain: FloatParam::new("Master gain", 0.8, FloatRange::Linear { min: 0.0, max: 1.0 }).with_value_to_string(pct()),
            volume: FloatParam::new("Volume", 0.8, FloatRange::Linear { min: 0.0, max: 1.5 }).with_value_to_string(pct()),
            pan: FloatParam::new("Pan", 0.0, FloatRange::Linear { min: -1.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{:+.0}", v * 100.0))),
            pitch: FloatParam::new("Pitch", 0.0, FloatRange::Linear { min: -24.0, max: 24.0 }).with_step_size(0.1).with_unit(" st"),
            cutoff: FloatParam::new("Cutoff", 8000.0, FloatRange::Skewed { min: 20.0, max: 20000.0, factor: FloatRange::skew_factor(-2.0) }).with_value_to_string(Arc::new(|v| format!("{v:.0} Hz"))),
            chop: Arc::new(RwLock::new(String::new())),
        }
    }
}

/// A sound from disk as the chopper plays it (an `.eaudio` too).
pub fn load_clip(path: &str) -> Result<Arc<Clip>, String> {
    let s = os_engine::sample::load(Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
    Ok(Arc::new(Clip { rate: s.rate, left: s.left, right: s.right }))
}

/// Where the editor puts what it writes (the `.eaudio` copies and the MIDI files).
pub fn out_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))).unwrap_or_else(std::env::temp_dir);
    base.join("eros-studio").join("chopper")
}

/// What the editor and the audio thread share: the editor's setting, a mailbox that hands a copy over without a lock the
/// audio thread would wait for, the keys the editor pressed and where the voices are for the playhead.
pub struct Shared {
    chop: Mutex<Chop>,
    mailbox: Mutex<Box<Chop>>,
    dirty: AtomicBool,
    text: Arc<RwLock<String>>,
    /// Keys the editor pressed / released since the audio thread looked (two words: keys 0..63 and 64..127).
    on: [AtomicU64; 2],
    off: [AtomicU64; 2],
    /// Bit n: slice n has a voice. The voices' positions (0..1 as f32 bits; negative: none).
    lit: AtomicU64,
    cursors: [AtomicU32; VOICES],
    cpu: AtomicU32,
    /// The host's tempo (f32 bits; 0: not known yet).
    bpm: AtomicU32,
    /// Where the `.eaudio` and MIDI files go.
    pub dir: PathBuf,
}

impl Shared {
    pub fn new(text: Arc<RwLock<String>>) -> Shared {
        Shared {
            chop: Mutex::new(Chop::default()),
            mailbox: Mutex::new(Box::default()),
            dirty: AtomicBool::new(false),
            text,
            on: [AtomicU64::new(0), AtomicU64::new(0)],
            off: [AtomicU64::new(0), AtomicU64::new(0)],
            lit: AtomicU64::new(0),
            cursors: std::array::from_fn(|_| AtomicU32::new((-1.0f32).to_bits())),
            cpu: AtomicU32::new(0),
            bpm: AtomicU32::new(0),
            dir: out_dir(),
        }
    }

    /// The setting as it is now (the sound is shared, not copied).
    pub fn snapshot(&self) -> Chop {
        self.chop.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// The setting as `.echop` text.
    pub fn text_now(&self) -> String {
        self.snapshot().to_text()
    }

    fn publish(&self, c: &Chop) {
        if let Ok(mut t) = self.text.write() {
            *t = c.to_text();
        }
        if let Ok(mut mb) = self.mailbox.lock() {
            **mb = c.clone();
        }
        self.dirty.store(true, Ordering::Release);
    }

    /// Changes the setting (`f` edits it) and hands it to the audio thread.
    pub fn edit(&self, f: impl FnOnce(&mut Chop)) {
        if let Ok(mut c) = self.chop.lock() {
            f(&mut c);
            c.clamp();
            self.publish(&c);
        }
    }

    /// Loads the sound of `path` (on this thread: from the editor or the loading code, never the audio thread). A Slice
    /// sound with no slices yet is cut at its transients.
    pub fn load(&self, path: &str) -> Result<(), String> {
        let clip = load_clip(path)?;
        self.edit(|c| {
            let name = Path::new(path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            *c = Chop { name, path: path.into(), clip: Some(clip), mode: c.mode, volume: c.volume, pan: c.pan, pitch: c.pitch, cutoff: c.cutoff, ..Chop::default() };
            if c.mode == Mode::Slice {
                c.slice_by_transients(6.0);
            }
        });
        Ok(())
    }

    /// Replaces the setting with `.echop` text; the sound it names is loaded (the rest is in even when it cannot be).
    pub fn set_text(&self, text: &str) -> Result<(), String> {
        let (mut c, _) = Chop::from_text(text);
        let mut result = Ok(());
        if !c.path.is_empty() {
            match load_clip(&c.path) {
                Ok(clip) => c.clip = Some(clip),
                Err(e) => result = Err(e),
            }
        }
        // A sound that came back may be shorter than the slices say.
        c.clamp();
        if let Ok(mut cur) = self.chop.lock() {
            *cur = c;
            self.publish(&cur);
        }
        result
    }

    fn load_text(&self) {
        let text = self.text.read().map(|t| t.clone()).unwrap_or_default();
        if !text.trim().is_empty() {
            let _ = self.set_text(&text);
        }
    }

    /// The tempo the host last said.
    pub fn host_bpm(&self) -> f32 {
        f32::from_bits(self.bpm.load(Ordering::Relaxed))
    }

    /// Re-times the sound: `ratio` times as long (without changing the pitch) and `semitones` up (without changing
    /// the length). Slow for long sounds: the editor's thread only.
    pub fn retime(&self, ratio: f64, semitones: f64, formants: bool) -> Result<(), String> {
        let c = self.snapshot();
        let clip = c.clip.as_ref().ok_or("no sound loaded")?;
        if (ratio - 1.0).abs() < 1e-6 && semitones.abs() < 1e-6 {
            return Ok(());
        }
        let new = chopper::retimed(clip, ratio, semitones, formants);
        self.edit(|c| c.use_retimed(new, ratio));
        Ok(())
    }

    /// Re-times the sound so that its own tempo is the host's. Needs the sound's tempo (`src_bpm`) and the host's.
    pub fn fit_to_host(&self) -> Result<f64, String> {
        let (c, host) = (self.snapshot(), self.host_bpm());
        if c.src_bpm <= 0.0 {
            return Err("the sound's tempo is not known: use Detect or set it".into());
        }
        if host <= 0.0 {
            return Err("the host's tempo is not known yet: play or start the transport once".into());
        }
        let ratio = f64::from(c.src_bpm / host);
        self.retime(ratio, 0.0, false)?;
        Ok(ratio)
    }

    /// Writes the sound as an `.eaudio` file in the plugin's folder; returns the path.
    pub fn compile_eaudio(&self) -> Result<PathBuf, String> {
        let c = self.snapshot();
        let clip = c.clip.as_ref().ok_or("no sound loaded")?;
        let sample = os_engine::sample::Sample { rate: clip.rate, left: clip.left.clone(), right: clip.right.clone() };
        let name = if c.name.is_empty() { "chop".to_string() } else { c.name.clone() };
        let mut meta = os_engine::eaudio::Meta::new(&name, clip.rate, clip.frames());
        meta.bpm = (c.src_bpm > 0.0).then_some(c.src_bpm);
        meta.root_note = (c.mode == Mode::Classic).then_some(c.root);
        let bytes = os_engine::eaudio::encode(&sample, &meta)?;
        let dir = self.dir.clone();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let safe: String = name.chars().map(|ch| if ch.is_alphanumeric() || " -_".contains(ch) { ch } else { '_' }).collect();
        let path = free_name(&dir, &safe, "eaudio");
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        Ok(path)
    }

    /// Writes the slices, one after the other as the sound goes, as a MIDI file (their keys, from C2) to import on a
    /// pattern; returns the path. The tempo is the sound's own, else the host's, else 120.
    pub fn dump_midi(&self) -> Result<PathBuf, String> {
        use os_smf::{Event, Kind, Smf, Track};
        let c = self.snapshot();
        let bpm = if c.src_bpm > 0.0 { c.src_bpm } else if self.host_bpm() > 0.0 { self.host_bpm() } else { 120.0 };
        let notes = c.sequence(bpm);
        if notes.is_empty() {
            return Err("no slices to write".into());
        }
        let ppq = 480.0;
        let mut events = vec![Event { tick: 0, kind: Kind::Tempo(os_smf::tempo_of_bpm(f64::from(bpm))) }];
        for (beat, len, key) in &notes {
            let (a, z) = ((beat * ppq).round() as u32, ((beat + len) * ppq).round() as u32);
            events.push(Event { tick: a, kind: Kind::NoteOn { channel: 0, key: *key, velocity: 100 } });
            events.push(Event { tick: z.max(a + 1), kind: Kind::NoteOff { channel: 0, key: *key, velocity: 0 } });
        }
        events.sort_by_key(|e| (e.tick, matches!(e.kind, Kind::NoteOn { .. })));
        let end = events.last().map_or(0, |e| e.tick);
        let mut track = Track { events };
        track.events.push(Event { tick: end, kind: Kind::Marker("Eros Chopper".into()) });
        let bytes = os_smf::write(&Smf { format: 0, ppq: 480, tracks: vec![track] });
        let dir = self.dir.clone();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = if c.name.is_empty() { "chop".to_string() } else { c.name.chars().map(|ch| if ch.is_alphanumeric() || " -_".contains(ch) { ch } else { '_' }).collect() };
        let path = free_name(&dir, &format!("{name} slices"), "mid");
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        Ok(path)
    }

    /// The editor's key goes down / up.
    pub fn press(&self, key: u8) {
        let (w, b) = ((usize::from(key) >> 6) & 1, 1u64 << (key & 63));
        self.off[w].fetch_and(!b, Ordering::AcqRel);
        self.on[w].fetch_or(b, Ordering::AcqRel);
    }

    pub fn release(&self, key: u8) {
        let (w, b) = ((usize::from(key) >> 6) & 1, 1u64 << (key & 63));
        self.off[w].fetch_or(b, Ordering::AcqRel);
    }

    /// Bit n: slice n has a voice playing.
    pub fn lit(&self) -> u64 {
        self.lit.load(Ordering::Relaxed)
    }

    /// Where the voices are in the sound, 0..1.
    pub fn cursors(&self) -> Vec<f32> {
        self.cursors.iter().map(|c| f32::from_bits(c.load(Ordering::Relaxed))).filter(|v| *v >= 0.0).collect()
    }

    pub fn cpu(&self) -> f32 {
        f32::from_bits(self.cpu.load(Ordering::Relaxed))
    }

    fn deliver(&self, engine: &mut Chopper) {
        if !self.dirty.swap(false, Ordering::Acquire) {
            return;
        }
        match self.mailbox.try_lock() {
            Ok(mut mb) => engine.swap(&mut mb),
            Err(_) => self.dirty.store(true, Ordering::Release),
        }
    }

    fn keys(&self, engine: &mut Chopper) {
        for w in 0..2 {
            let (on, off) = (self.on[w].swap(0, Ordering::AcqRel), self.off[w].swap(0, Ordering::AcqRel));
            for n in 0..64u8 {
                let key = (w as u8) * 64 + n;
                if on >> n & 1 == 1 {
                    engine.note_on(key, 0.9);
                }
                if off >> n & 1 == 1 {
                    engine.note_off(key);
                }
            }
        }
    }

    fn meter(&self, engine: &Chopper, took: f32) {
        let mut bits = 0u64;
        for slice in 0..chopper::MAX_SLICES {
            if engine.playing(slice) > 0 {
                bits |= 1 << slice;
            }
        }
        self.lit.store(bits, Ordering::Relaxed);
        for (a, v) in self.cursors.iter().zip(engine.cursors()) {
            a.store(v.to_bits(), Ordering::Relaxed);
        }
        let old = self.cpu();
        self.cpu.store((old * 0.9 + took.clamp(0.0, 1.0) * 0.1).to_bits(), Ordering::Relaxed);
    }
}

/// `dir/stem.ext`, or the first of `stem 2.ext`, `stem 3.ext`... that is not there yet.
fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} {n}.{ext}"));
        n += 1;
    }
    path
}

impl ChopParams {
    /// Writes the host's controls into the engine's setting (nothing is allocated).
    pub fn fill(&self, c: &mut Chop, gain: &mut f32) {
        *gain = self.gain.value();
        c.volume = self.volume.value();
        c.pan = self.pan.value();
        c.pitch = self.pitch.value();
        c.cutoff = self.cutoff.value();
    }
}

pub struct ErosChopper {
    params: Arc<ChopParams>,
    shared: Arc<Shared>,
    engine: Chopper,
    rate: f32,
}

impl Default for ErosChopper {
    fn default() -> ErosChopper {
        let params = Arc::new(ChopParams::default());
        let shared = Arc::new(Shared::new(params.chop.clone()));
        ErosChopper { params, shared, engine: Chopper::new(44100.0), rate: 44100.0 }
    }
}

impl Plugin for ErosChopper {
    const NAME: &'static str = NAME_SHOWN;
    const VENDOR: &'static str = "Eros Studio";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout { main_input_channels: None, main_output_channels: NonZeroU32::new(2), ..AudioIOLayout::const_default() }];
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
        // The state the host restored names the sample; it is read here, not while playing.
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
        for ch in buffer.as_slice().iter_mut() {
            ch.fill(0.0);
        }
        self.shared.deliver(&mut self.engine);
        self.shared.keys(&mut self.engine);
        let mut gain = 0.0;
        self.params.fill(self.engine.chop_mut(), &mut gain);
        self.engine.gain = gain;
        if let Some(t) = ctx.transport().tempo {
            self.engine.set_tempo(t as f32);
            self.shared.bpm.store((t as f32).to_bits(), Ordering::Relaxed);
        }
        let mut at = 0;
        while let Some(ev) = ctx.next_event() {
            let t = (ev.timing() as usize).min(len);
            if t > at {
                render(&mut self.engine, buffer, at, t);
                at = t;
            }
            match ev {
                NoteEvent::NoteOn { key: Key::Number(note), velocity, .. } => self.engine.note_on(note, velocity),
                NoteEvent::NoteOff { key: Key::Number(note), .. } => self.engine.note_off(note),
                NoteEvent::MidiCC { cc: 120 | 123, .. } => self.engine.all_off(),
                _ => {}
            }
        }
        if at < len {
            render(&mut self.engine, buffer, at, len);
        }
        self.shared.meter(&self.engine, started.elapsed().as_secs_f32() / (len as f32 / self.rate).max(1e-6));
        if self.engine.active_voices() > 0 { ProcessStatus::KeepAlive } else { ProcessStatus::Normal }
    }
}

fn render(engine: &mut Chopper, buffer: &mut Buffer, a: usize, b: usize) {
    if let [l, r, ..] = buffer.as_slice() {
        engine.render(&mut [&mut l[a..b], &mut r[a..b]]);
    }
}

impl ClapPlugin for ErosChopper {
    const CLAP_ID: &'static str = "org.erosstudio.eros-chopper";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Eros Studio's sampler and slicer");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Instrument, ClapFeature::Sampler, ClapFeature::Stereo];
}

impl Vst3Plugin for ErosChopper {
    const VST3_CLASS_ID: [u8; 16] = *b"ErosStudioChoppr";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Sampler];
}

#[cfg(not(feature = "linked"))]
nice_export_clap!(ErosChopper);
#[cfg(not(feature = "linked"))]
nice_export_vst3!(ErosChopper);
os_plugkit::linked_clap_entry!(ErosChopper);

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("eros-chopper-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A WAV of four hits of different pitches, half a second each.
    fn wav(dir: &Path) -> String {
        let mut x = Vec::new();
        for hz in [200.0f32, 400.0, 800.0, 1600.0] {
            for i in 0..24000 {
                let v = (std::f32::consts::TAU * hz * i as f32 / 48000.0).sin() * 0.7 * (-(i as f32) / 48000.0 * 6.0).exp().max(0.05);
                x.extend([v, v]);
            }
        }
        let path = dir.join("break.wav");
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(&path).unwrap(), 48000, &x).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn the_defaults_fill_a_default_setting() {
        let p = ChopParams::default();
        let mut c = Chop::default();
        let mut g = 0.0;
        p.fill(&mut c, &mut g);
        assert_eq!(c, Chop::default());
        assert!((g - 0.8).abs() < 1e-6);
        assert_eq!(p.param_map().len(), 5);
    }

    #[test]
    fn a_loaded_sound_is_cut_reaches_the_audio_thread_and_comes_back_from_the_saved_text() {
        let d = tmp("load");
        let path = wav(&d);
        let params = ChopParams::default();
        let shared = Shared::new(params.chop.clone());
        shared.load(&path).unwrap();
        assert!(shared.load("/no/such.wav").is_err());
        let c = shared.snapshot();
        assert_eq!(c.slices.len(), 4, "cut at its hits");
        let mut engine = Chopper::new(48000.0);
        shared.deliver(&mut engine);
        engine.note_on(chopper::BASE_NOTE + 2, 1.0);
        assert_eq!(engine.playing(2), 1);
        // The state comes back.
        let again = Shared::new(params.chop.clone());
        again.load_text();
        assert_eq!(again.snapshot().slices, c.slices);
        assert!(again.snapshot().clip.is_some());
        // A sound that is gone leaves the rest of the setting in and says so.
        let missing = Shared::new(Arc::new(RwLock::new(String::new())));
        assert!(missing.set_text(&c.to_text().replace(&path, "/gone.wav")).is_err());
        assert_eq!(missing.snapshot().slices, c.slices);
    }

    #[test]
    fn keys_from_the_editor_play_and_stop() {
        let d = tmp("keys");
        let shared = Shared::new(Arc::new(RwLock::new(String::new())));
        shared.load(&wav(&d)).unwrap();
        let mut engine = Chopper::new(48000.0);
        shared.deliver(&mut engine);
        shared.press(chopper::BASE_NOTE);
        shared.press(100);
        shared.keys(&mut engine);
        assert_eq!(engine.active_voices(), 1, "key 100 has no slice");
        shared.meter(&engine, 0.1);
        assert_eq!(shared.lit(), 1);
        assert_eq!(shared.cursors().len(), 1);
    }

    #[test]
    fn retiming_to_the_host_tempo_and_the_two_files_it_writes() {
        let d = tmp("files");
        let mut shared = Shared::new(Arc::new(RwLock::new(String::new())));
        shared.dir = d.join("out");
        shared.load(&wav(&d)).unwrap();
        assert!(shared.fit_to_host().is_err(), "no tempo yet");
        shared.edit(|c| {
            c.slice_by_grid(1.0, 120.0);
        });
        assert!(shared.fit_to_host().is_err(), "the host's tempo is not known");
        shared.bpm.store(60.0f32.to_bits(), Ordering::Relaxed);
        let ratio = shared.fit_to_host().unwrap();
        assert!((ratio - 2.0).abs() < 1e-6);
        let c = shared.snapshot();
        assert!((c.clip.as_ref().unwrap().frames() as f32 / 96000.0 - 2.0).abs() < 0.02);
        assert_eq!(c.src_bpm, 60.0);
        // .eaudio
        let e = shared.compile_eaudio().unwrap();
        let bytes = std::fs::read(&e).unwrap();
        assert!(os_engine::eaudio::is_eaudio(&bytes));
        assert!(load_clip(&e.to_string_lossy()).is_ok(), "the file plays back");
        // MIDI: four notes, one per slice, in order.
        let m = shared.dump_midi().unwrap();
        let smf = os_smf::read(&std::fs::read(&m).unwrap()).unwrap();
        let keys: Vec<u8> = smf.tracks[0].events.iter().filter_map(|e| if let os_smf::Kind::NoteOn { key, .. } = e.kind { Some(key) } else { None }).collect();
        assert_eq!(keys, vec![36, 37, 38, 39]);
    }
}
