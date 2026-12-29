// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Voice: a singing voice as a VST3 / CLAP plugin (nice-plug), from `os_dsp::voice` (a formant synthesizer: no samples,
//! no neural model). Every MIDI note sings the next syllable of the lyric (written as "la-la-lá mi ra"; it starts again at the
//! end); the voice is a profile (`.evoice`, set or read from a recording) that the host's Formant, Breath, Growl and Bright
//! controls move; the vibrato follows the tempo when the profile says so; and the note can bring harmony voices (a third, a fifth,
//! an octave), spread in the stereo field and with their own formant shift so they do not sit on the lead.

#[cfg(all(feature = "editor", any(target_os = "linux", target_os = "macos")))]
pub mod editor;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use nice_plug::midi::Key;
use nice_plug::prelude::*;
use os_dsp::voice::{extract, Profile, Singer, Syllable, Voicing};
use os_dsp::voice_score::Score;

pub const NAME_SHOWN: &str = "Eros Voice";
/// Lead voices at once; each can bring two harmony voices.
pub const LEADS: usize = 4;

#[derive(Enum, PartialEq, Clone, Copy, Debug)]
pub enum Harmony {
    #[name = "Off"]
    Off,
    #[name = "Third"]
    Third,
    #[name = "Fifth"]
    Fifth,
    #[name = "Octave"]
    Octave,
    #[name = "Triad"]
    Triad,
    #[name = "Octave down"]
    Below,
}

impl Harmony {
    /// The notes above (or below) the lead that are sung, in semitones.
    pub fn intervals(self) -> [Option<i32>; 2] {
        match self {
            Harmony::Off => [None, None],
            Harmony::Third => [Some(4), None],
            Harmony::Fifth => [Some(7), None],
            Harmony::Octave => [Some(12), None],
            Harmony::Triad => [Some(4), Some(7)],
            Harmony::Below => [Some(-12), None],
        }
    }
}

#[derive(Params)]
pub struct VoiceParams {
    #[id = "gain"]
    pub gain: FloatParam,
    /// Added to the profile's own values.
    #[id = "formant"]
    pub formant: FloatParam,
    #[id = "breath"]
    pub breath: FloatParam,
    #[id = "growl"]
    pub growl: FloatParam,
    #[id = "bright"]
    pub bright: FloatParam,
    #[id = "harmony"]
    pub harmony: EnumParam<Harmony>,
    #[id = "hmix"]
    pub harmony_mix: FloatParam,
    /// The profile as `.evoice` text, and the lyric.
    #[persist = "voice"]
    pub profile: Arc<RwLock<String>>,
    #[persist = "lyric"]
    pub lyric: Arc<RwLock<String>>,
    /// The notes of the Sample tab (the score's text).
    #[persist = "score"]
    pub score: Arc<RwLock<String>>,
}

impl Default for VoiceParams {
    fn default() -> VoiceParams {
        let pct = || Arc::new(|v: f32| format!("{:+.0} %", v * 100.0)) as Arc<dyn Fn(f32) -> String + Send + Sync>;
        VoiceParams {
            gain: FloatParam::new("Gain", 0.8, FloatRange::Linear { min: 0.0, max: 1.5 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0))),
            formant: FloatParam::new("Formant shift", 0.0, FloatRange::Linear { min: -12.0, max: 12.0 }).with_step_size(0.1).with_unit(" st"),
            breath: FloatParam::new("Breathiness", 0.0, FloatRange::Linear { min: -1.0, max: 1.0 }).with_value_to_string(pct()),
            growl: FloatParam::new("Growl", 0.0, FloatRange::Linear { min: -1.0, max: 1.0 }).with_value_to_string(pct()),
            bright: FloatParam::new("Brightness", 0.0, FloatRange::Linear { min: -1.0, max: 1.0 }).with_value_to_string(pct()),
            harmony: EnumParam::new("Harmony", Harmony::Off),
            harmony_mix: FloatParam::new("Harmony level", 0.6, FloatRange::Linear { min: 0.0, max: 1.0 }).with_value_to_string(Arc::new(|v| format!("{:.0} %", v * 100.0))),
            profile: Arc::new(RwLock::new(String::new())),
            lyric: Arc::new(RwLock::new(String::new())),
            score: Arc::new(RwLock::new(String::new())),
        }
    }
}

impl VoiceParams {
    /// The profile's numbers moved by the host's controls.
    pub fn voicing(&self, base: &Voicing) -> Voicing {
        let mut v = *base;
        v.shift += self.formant.value();
        v.breath += self.breath.value();
        v.growl += self.growl.value();
        v.bright += self.bright.value() * 0.5;
        v.gain *= self.gain.value();
        v.clamp();
        v
    }
}

pub const DEFAULT_LYRIC: &str = "la";

/// The most notes the Sample tab plays.
pub const MAX_NOTES: usize = 512;

/// A note of the score as the audio thread plays it.
#[derive(Clone, Copy)]
pub struct PlayNote {
    pub start: f32,
    pub end: f32,
    pub pitch: u8,
    pub vel: f32,
    pub syl: Option<Syllable>,
}

/// What the editor and the audio thread share.
pub struct Shared {
    profile: Mutex<Profile>,
    voicing: Mutex<Voicing>,
    syllables: Mutex<Vec<Syllable>>,
    mailbox: Mutex<Vec<Syllable>>,
    lyric_dirty: AtomicBool,
    profile_text: Arc<RwLock<String>>,
    lyric_text: Arc<RwLock<String>>,
    score: Mutex<Score>,
    score_text: Arc<RwLock<String>>,
    play_mailbox: Mutex<Vec<PlayNote>>,
    play_dirty: AtomicBool,
    /// Where the host's playhead is (beats, as bits), for the editor.
    beat: AtomicU32,
    /// Which syllable is next (for the editor's marker), and how many voices sing.
    next: AtomicU32,
    voices: AtomicU32,
}

impl Shared {
    pub fn new(profile_text: Arc<RwLock<String>>, lyric_text: Arc<RwLock<String>>, score_text: Arc<RwLock<String>>) -> Shared {
        let profile = Profile::new("Voice");
        Shared {
            voicing: Mutex::new(profile.v),
            profile: Mutex::new(profile),
            syllables: Mutex::new(Syllable::lyric(DEFAULT_LYRIC)),
            mailbox: Mutex::new(Syllable::lyric(DEFAULT_LYRIC)),
            lyric_dirty: AtomicBool::new(true),
            profile_text,
            lyric_text,
            score: Mutex::new(Score::default()),
            score_text,
            play_mailbox: Mutex::new(Vec::new()),
            play_dirty: AtomicBool::new(false),
            beat: AtomicU32::new(0),
            next: AtomicU32::new(0),
            voices: AtomicU32::new(0),
        }
    }

    pub fn profile(&self) -> Profile {
        self.profile.lock().map(|p| p.clone()).unwrap_or_else(|_| Profile::new("Voice"))
    }

    /// Changes the voice (`f` edits the profile).
    pub fn edit_profile(&self, f: impl FnOnce(&mut Profile)) {
        if let Ok(mut p) = self.profile.lock() {
            f(&mut p);
            p.v.clamp();
            if let Ok(mut t) = self.profile_text.write() {
                *t = p.to_text();
            }
            if let Ok(mut v) = self.voicing.lock() {
                *v = p.v;
            }
        }
    }

    pub fn set_profile(&self, profile: Profile) {
        self.edit_profile(|p| *p = profile);
    }

    pub fn lyric(&self) -> String {
        self.lyric_text.read().map(|t| t.clone()).unwrap_or_default()
    }

    /// Sets the lyric: its syllables are what the next notes sing, from the first again.
    pub fn set_lyric(&self, text: &str) {
        if let Ok(mut t) = self.lyric_text.write() {
            *t = text.into();
        }
        let syl = Syllable::lyric(if text.trim().is_empty() { DEFAULT_LYRIC } else { text });
        if let Ok(mut s) = self.syllables.lock() {
            s.clone_from(&syl);
        }
        if let Ok(mut mb) = self.mailbox.lock() {
            *mb = syl;
        }
        self.lyric_dirty.store(true, Ordering::Release);
    }

    pub fn syllable_count(&self) -> usize {
        self.syllables.lock().map(|s| s.len()).unwrap_or(0)
    }

    /// The syllable the next note sings (0-based), for the editor to mark.
    pub fn next_syllable(&self) -> u32 {
        self.next.load(Ordering::Relaxed)
    }

    pub fn voices(&self) -> u32 {
        self.voices.load(Ordering::Relaxed)
    }

    pub fn score(&self) -> Score {
        self.score.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Changes the score (`f` edits it); it is saved in the state and handed to the audio thread.
    pub fn edit_score(&self, f: impl FnOnce(&mut Score)) {
        let Ok(mut sc) = self.score.lock() else { return };
        f(&mut sc);
        sc.notes.truncate(MAX_NOTES);
        sc.sort();
        if let Ok(mut t) = self.score_text.write() {
            *t = sc.to_text();
        }
        let notes: Vec<PlayNote> = sc
            .notes
            .iter()
            .map(|n| PlayNote { start: n.start, end: n.start + n.len, pitch: n.pitch, vel: n.vel, syl: Syllable::parse(&n.text) })
            .collect();
        if let Ok(mut mb) = self.play_mailbox.lock() {
            *mb = notes;
        }
        self.play_dirty.store(true, Ordering::Release);
    }

    /// The host's playhead in beats (0 when stopped).
    pub fn beat(&self) -> f32 {
        f32::from_bits(self.beat.load(Ordering::Relaxed))
    }

    fn deliver_notes(&self, into: &mut Vec<PlayNote>) {
        if !self.play_dirty.swap(false, Ordering::Acquire) {
            return;
        }
        match self.play_mailbox.try_lock() {
            Ok(mut mb) => std::mem::swap(into, &mut mb),
            Err(_) => self.play_dirty.store(true, Ordering::Release),
        }
    }

    fn load_state(&self) {
        let text = self.score_text.read().map(|t| t.clone()).unwrap_or_default();
        if !text.trim().is_empty() {
            let (score, _) = Score::from_text(&text);
            self.edit_score(|s| *s = score);
        }
        let text = self.profile_text.read().map(|t| t.clone()).unwrap_or_default();
        if !text.trim().is_empty() {
            self.set_profile(Profile::from_text(&text).0);
        }
        let lyric = self.lyric();
        if !lyric.trim().is_empty() {
            self.set_lyric(&lyric);
        }
    }

    /// Reads the voice of the recording at `path` (a voice for the plugin: the file is not kept). Decoding and analysis run on the
    /// calling thread, never the audio thread.
    pub fn voice_from_file(&self, path: &Path) -> Result<Profile, String> {
        let s = os_engine::sample::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let p = extract(&s.left, &s.right, s.rate, &name);
        self.set_profile(p.clone());
        Ok(p)
    }

    fn deliver(&self, into: &mut Vec<Syllable>) {
        if !self.lyric_dirty.swap(false, Ordering::Acquire) {
            return;
        }
        match self.mailbox.try_lock() {
            // The old list goes into the mailbox, for the editor's side to drop.
            Ok(mut mb) => std::mem::swap(into, &mut mb),
            Err(_) => self.lyric_dirty.store(true, Ordering::Release),
        }
    }

    fn base(&self) -> Option<Voicing> {
        self.voicing.try_lock().ok().map(|v| *v)
    }
}

/// What happens at a time within a block.
#[derive(Clone, Copy)]
enum Ev {
    On(u8, f32, Option<Syllable>),
    Off(u8),
    AllOff,
}

/// A lead voice and its two harmony voices.
#[derive(Clone, Copy)]
struct Lead {
    key: u8,
    held: bool,
    age: u32,
    singers: [Singer; 3],
    /// Which of the harmony singers sing this note.
    harm: [bool; 2],
}

pub struct ErosVoice {
    params: Arc<VoiceParams>,
    shared: Arc<Shared>,
    leads: [Lead; LEADS],
    syllables: Vec<Syllable>,
    play: Vec<PlayNote>,
    /// Score notes that have started and not ended: (pitch, end beat).
    sounding: Vec<(u8, f32)>,
    events: Vec<(usize, Ev)>,
    next_note: usize,
    was_playing: bool,
    expect_beat: f64,
    pos: usize,
    clock: u32,
    rate: f32,
    last_voicing: Voicing,
}

impl Default for ErosVoice {
    fn default() -> ErosVoice {
        let params = Arc::new(VoiceParams::default());
        let shared = Arc::new(Shared::new(params.profile.clone(), params.lyric.clone(), params.score.clone()));
        let s = Singer::new(44100.0);
        let lead = Lead { key: 0, held: false, age: 0, singers: [s; 3], harm: [false; 2] };
        ErosVoice { params, shared, leads: [lead; LEADS], syllables: Vec::with_capacity(512), play: Vec::with_capacity(MAX_NOTES), sounding: Vec::with_capacity(32), events: Vec::with_capacity(1024), next_note: 0, was_playing: false, expect_beat: 0.0, pos: 0, clock: 0, rate: 44100.0, last_voicing: Voicing::default() }
    }
}

/// The harmony voices' own voicing: a little smaller tract and more air, so they sit behind the lead.
fn harmony_voicing(v: &Voicing, slot: usize) -> Voicing {
    let mut h = *v;
    h.shift += if slot == 0 { 1.5 } else { -1.0 };
    h.breath = (h.breath + 0.12).min(1.0);
    h.bright = (h.bright - 0.1).max(0.0);
    h.vib_cents *= 0.8;
    h.clamp();
    h
}

fn pan_gains(pan: f32) -> (f32, f32) {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    (a.cos() * std::f32::consts::SQRT_2, a.sin() * std::f32::consts::SQRT_2)
}

impl ErosVoice {
    fn note_on(&mut self, key: u8, vel: f32, syl: Option<Syllable>) {
        if self.syllables.is_empty() {
            return;
        }
        // A free voice, or the oldest.
        let i = self.leads.iter().position(|l| !l.singers[0].active()).unwrap_or_else(|| (0..LEADS).min_by_key(|i| self.leads[*i].age).unwrap_or(0));
        self.clock = self.clock.wrapping_add(1);
        let syl = match syl {
            Some(s) => s,
            None => {
                let s = self.syllables[self.pos % self.syllables.len()];
                self.pos = (self.pos + 1) % self.syllables.len();
                self.shared.next.store(self.pos as u32, Ordering::Relaxed);
                s
            }
        };
        let hz = os_dsp::voice::hz_of(key);
        let harm = self.params.harmony.value().intervals();
        let mix = self.params.harmony_mix.value();
        let lead = &mut self.leads[i];
        lead.key = key;
        lead.held = true;
        lead.age = self.clock;
        lead.singers[0].note_on(&syl, hz, vel);
        for (s, iv) in harm.iter().enumerate() {
            lead.harm[s] = iv.is_some();
            if let Some(iv) = iv {
                // a few cents apart, as separate singers are
                let detune = if s == 0 { 1.004 } else { 0.996 };
                lead.singers[s + 1].note_on(&syl, hz * (*iv as f32 / 12.0).exp2() * detune, vel * mix);
            }
        }
    }

    fn note_off(&mut self, key: u8) {
        for l in &mut self.leads {
            if l.held && l.key == key {
                l.held = false;
                for s in &mut l.singers {
                    s.note_off();
                }
            }
        }
    }

    fn all_off(&mut self) {
        for l in &mut self.leads {
            l.held = false;
            for s in &mut l.singers {
                s.all_off();
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let (cl, cr) = pan_gains(0.0);
        let (ll, lr) = pan_gains(-0.55);
        let (rl, rr) = pan_gains(0.55);
        for i in 0..left.len() {
            let (mut l, mut r) = (0.0, 0.0);
            for lead in &mut self.leads {
                if lead.singers[0].active() {
                    let x = lead.singers[0].tick();
                    l += x * cl;
                    r += x * cr;
                }
                for s in 0..2 {
                    if lead.harm[s] && lead.singers[s + 1].active() {
                        let x = lead.singers[s + 1].tick();
                        let (gl, gr) = if s == 0 { (ll, lr) } else { (rl, rr) };
                        l += x * gl;
                        r += x * gr;
                    }
                }
            }
            left[i] += l * 0.5;
            right[i] += r * 0.5;
        }
    }

    fn set_voicing(&mut self, v: &Voicing, bpm: f32) {
        self.last_voicing = *v;
        for lead in &mut self.leads {
            lead.singers[0].set_voicing(v);
            lead.singers[0].set_tempo(bpm);
            for s in 0..2 {
                lead.singers[s + 1].set_voicing(&harmony_voicing(v, s));
                lead.singers[s + 1].set_tempo(bpm);
            }
        }
    }
}

impl Plugin for ErosVoice {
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
        self.rate = config.sample_rate;
        for l in &mut self.leads {
            for s in &mut l.singers {
                s.set_rate(config.sample_rate);
            }
        }
        self.shared.load_state();
        self.shared.deliver(&mut self.syllables);
        true
    }

    fn reset(&mut self) {
        self.all_off();
        self.pos = 0;
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let len = buffer.samples();
        for ch in buffer.as_slice().iter_mut() {
            ch.fill(0.0);
        }
        self.shared.deliver(&mut self.syllables);
        if self.pos >= self.syllables.len() {
            self.pos = 0;
        }
        let bpm = ctx.transport().tempo.unwrap_or(120.0) as f32;
        if let Some(base) = self.shared.base() {
            let v = self.params.voicing(&base);
            self.set_voicing(&v, bpm);
        }
        // The block's events: the host's MIDI and the notes of the score, in time order.
        self.shared.deliver_notes(&mut self.play);
        self.events.clear();
        while let Some(ev) = ctx.next_event() {
            let t = (ev.timing() as usize).min(len);
            match ev {
                NoteEvent::NoteOn { key: Key::Number(note), velocity, .. } => self.events.push((t, Ev::On(note, velocity, None))),
                NoteEvent::NoteOff { key: Key::Number(note), .. } => self.events.push((t, Ev::Off(note))),
                NoteEvent::MidiCC { cc: 120 | 123, .. } => self.events.push((t, Ev::AllOff)),
                _ => {}
            }
        }
        let transport = ctx.transport();
        let playing = transport.playing;
        if let (true, Some(beat0)) = (playing, transport.pos_beats()) {
            let per_sample = f64::from(bpm) / 60.0 / f64::from(self.rate);
            let beat1 = beat0 + len as f64 * per_sample;
            self.shared.beat.store((beat0 as f32).to_bits(), Ordering::Relaxed);
            if !self.was_playing || (beat0 - self.expect_beat).abs() > 0.02 {
                // Started or jumped: silence the score's notes and find the first one still to come.
                if !self.sounding.is_empty() {
                    self.events.push((0, Ev::AllOff));
                    self.sounding.clear();
                }
                self.next_note = self.play.partition_point(|n| f64::from(n.start) < beat0 - 1e-4);
            }
            for i in (0..self.sounding.len()).rev() {
                let (pitch, end) = self.sounding[i];
                if f64::from(end) < beat1 {
                    let t = (((f64::from(end) - beat0) / per_sample).max(0.0) as usize).min(len);
                    self.events.push((t, Ev::Off(pitch)));
                    self.sounding.swap_remove(i);
                }
            }
            while let Some(n) = self.play.get(self.next_note) {
                if f64::from(n.start) >= beat1 {
                    break;
                }
                let t = (((f64::from(n.start) - beat0) / per_sample).max(0.0) as usize).min(len);
                self.events.push((t, Ev::On(n.pitch, n.vel, n.syl)));
                if self.sounding.len() < 32 {
                    self.sounding.push((n.pitch, n.end));
                }
                self.next_note += 1;
            }
            // a note that is both started and ended inside this block
            for i in (0..self.sounding.len()).rev() {
                let (pitch, end) = self.sounding[i];
                if f64::from(end) < beat1 {
                    let t = (((f64::from(end) - beat0) / per_sample).max(0.0) as usize).min(len);
                    self.events.push((t.max(1).min(len), Ev::Off(pitch)));
                    self.sounding.swap_remove(i);
                }
            }
            self.expect_beat = beat1;
        } else {
            if self.was_playing && !self.sounding.is_empty() {
                self.events.push((0, Ev::AllOff));
                self.sounding.clear();
            }
            self.shared.beat.store(0, Ordering::Relaxed);
        }
        self.was_playing = playing;
        self.events.sort_unstable_by_key(|(t, _)| *t);
        let mut at = 0;
        for i in 0..self.events.len() {
            let (t, ev) = self.events[i];
            if t > at {
                if let [l, r, ..] = buffer.as_slice() {
                    self.render(&mut l[at..t], &mut r[at..t]);
                }
                at = t;
            }
            match ev {
                Ev::On(note, velocity, syl) => self.note_on(note, velocity, syl),
                Ev::Off(note) => self.note_off(note),
                Ev::AllOff => self.all_off(),
            }
        }
        if at < len
            && let [l, r, ..] = buffer.as_slice()
        {
            self.render(&mut l[at..], &mut r[at..]);
        }
        let n = self.leads.iter().filter(|l| l.singers[0].active()).count() as u32;
        self.shared.voices.store(n, Ordering::Relaxed);
        if n > 0 { ProcessStatus::KeepAlive } else { ProcessStatus::Normal }
    }
}

impl ClapPlugin for ErosVoice {
    const CLAP_ID: &'static str = "org.erosstudio.eros-voice";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Eros Studio's singing voice synthesizer");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::Instrument, ClapFeature::Synthesizer, ClapFeature::Stereo];
}

impl Vst3Plugin for ErosVoice {
    const VST3_CLASS_ID: [u8; 16] = *b"ErosStudioVoice!";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Instrument, Vst3SubCategory::Synth];
}

#[cfg(not(feature = "linked"))]
nice_export_clap!(ErosVoice);
#[cfg(not(feature = "linked"))]
nice_export_vst3!(ErosVoice);
os_plugkit::linked_clap_entry!(ErosVoice);

#[cfg(test)]
mod tests {
    use super::*;
    use os_dsp::voice::{render_phrase, PhraseNote};

    fn shared() -> (Shared, Arc<RwLock<String>>, Arc<RwLock<String>>) {
        let (p, l) = (Arc::new(RwLock::new(String::new())), Arc::new(RwLock::new(String::new())));
        (Shared::new(p.clone(), l.clone(), Arc::new(RwLock::new(String::new()))), p, l)
    }

    fn plugin() -> ErosVoice {
        let mut v = ErosVoice::default();
        for l in &mut v.leads {
            for s in &mut l.singers {
                s.set_rate(44100.0);
            }
        }
        v.shared.deliver(&mut v.syllables);
        v
    }

    fn render_secs(v: &mut ErosVoice, secs: f32) -> (Vec<f32>, Vec<f32>) {
        let n = (secs * 44100.0) as usize;
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        v.render(&mut l, &mut r);
        (l, r)
    }

    #[test]
    fn the_lyric_gives_a_syllable_to_each_note_and_starts_again_at_the_end() {
        let mut v = plugin();
        v.shared.set_lyric("la mi");
        v.shared.deliver(&mut v.syllables);
        assert_eq!(v.syllables.len(), 2);
        assert_eq!(v.shared.syllable_count(), 2);
        for n in [60u8, 62, 64] {
            v.note_on(n, 0.9, None);
            let _ = render_secs(&mut v, 0.05);
            v.note_off(n);
        }
        assert_eq!(v.pos, 1, "la, mi, la: the next is mi");
        assert_eq!(v.shared.next_syllable(), 1);
        // An empty lyric sings the default.
        v.shared.set_lyric("   ");
        v.shared.deliver(&mut v.syllables);
        assert_eq!(v.syllables.len(), 1);
    }

    #[test]
    fn the_score_is_saved_in_the_state_and_reaches_the_audio_thread_in_order() {
        let mut v = plugin();
        v.shared.edit_score(|sc| {
            sc.notes.push(os_dsp::voice_score::ScoreNote { start: 2.0, len: 1.0, pitch: 64, vel: 0.8, text: "mi".into() });
            sc.notes.push(os_dsp::voice_score::ScoreNote { start: 0.0, len: 1.0, pitch: 60, vel: 0.8, text: String::new() });
        });
        v.shared.deliver_notes(&mut v.play);
        assert_eq!(v.play.len(), 2);
        assert_eq!(v.play[0].pitch, 60, "sorted by start");
        assert!(v.play[0].syl.is_none(), "an empty text takes the next syllable of the lyric");
        assert!(v.play[1].syl.is_some());
        let saved = v.params.score.read().unwrap().clone();
        let again = Shared::new(Arc::new(RwLock::new(String::new())), Arc::new(RwLock::new(String::new())), Arc::new(RwLock::new(saved)));
        again.load_state();
        assert_eq!(again.score().notes.len(), 2);
    }

    #[test]
    fn a_note_sings_at_its_pitch_and_harmony_adds_voices_to_both_sides() {
        let mut v = plugin();
        v.note_on(69, 0.9, None);
        let (l, r) = render_secs(&mut v, 0.6);
        let mid = 20000;
        let f = os_dsp::pitch::yin(&l[mid..mid + 4096], 44100).unwrap();
        assert!((f / 440.0 - 1.0).abs() < 0.05, "{f} Hz");
        let (el, er): (f32, f32) = (l.iter().map(|x| x * x).sum(), r.iter().map(|x| x * x).sum());
        assert!((el / er - 1.0).abs() < 0.05, "a lead alone is in the middle");
        v.all_off();
        // With a triad, the right side differs from the left (third left, fifth right) and there is more sound.
        v.params = Arc::new(VoiceParams { harmony: EnumParam::new("Harmony", Harmony::Triad), ..VoiceParams::default() });
        v.note_on(69, 0.9, None);
        let (l2, r2) = render_secs(&mut v, 0.6);
        let (e2l, e2r): (f32, f32) = (l2.iter().map(|x| x * x).sum(), r2.iter().map(|x| x * x).sum());
        assert!(e2l + e2r > 1.2 * (el + er), "the harmony voices add sound");
        assert!((e2l / e2r - 1.0).abs() > 0.02, "the two harmony voices sit on different sides");
        assert!(v.leads[0].harm == [true, true]);
    }

    #[test]
    fn notes_end_voices_are_stolen_and_a_stopped_voice_is_silent() {
        let mut v = plugin();
        for k in 0..6u8 {
            v.note_on(60 + k, 0.8, None);
        }
        assert_eq!(v.leads.iter().filter(|l| l.singers[0].active()).count(), LEADS, "four lead voices at most");
        v.note_off(63);
        for k in 0..6u8 {
            v.note_off(60 + k);
        }
        let _ = render_secs(&mut v, 0.8);
        assert!(v.leads.iter().all(|l| !l.singers[0].active()));
        let (l, _) = render_secs(&mut v, 0.1);
        assert!(l.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn the_profile_and_the_lyric_are_saved_and_come_back_and_the_host_controls_move_the_voice() {
        let (sh, p, l) = shared();
        sh.edit_profile(|pr| {
            pr.name = "Alto".into();
            pr.v.shift = 3.0;
        });
        sh.set_lyric("ba-ba-ba");
        let again = Shared::new(p.clone(), l.clone(), Arc::new(RwLock::new(String::new())));
        again.load_state();
        assert_eq!((again.profile().name.as_str(), again.profile().v.shift), ("Alto", 3.0));
        assert_eq!(again.syllable_count(), 3);
        let range = FloatRange::Linear { min: -12.0, max: 12.0 };
        let params = VoiceParams { formant: FloatParam::new("F", 2.0, range), breath: FloatParam::new("B", 0.3, FloatRange::Linear { min: -1.0, max: 1.0 }), ..VoiceParams::default() };
        let v = params.voicing(&again.profile().v);
        assert!((v.shift - 5.0).abs() < 1e-5 && v.breath > again.profile().v.breath + 0.29);
    }

    #[test]
    fn a_recording_gives_the_plugin_a_new_voice() {
        let d = std::env::temp_dir().join(format!("eros-voice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let notes: Vec<(&str, u8)> = vec![("la", 57), ("mi", 59), ("ba", 57), ("nu", 55)];
        let phrase: Vec<PhraseNote> = notes.iter().enumerate().map(|(i, (t, n))| PhraseNote { text: t, note: *n, start: 0.05 + i as f32 * 0.5, len: 0.45 }).collect();
        let x = render_phrase(&Voicing { shift: 4.0, vib_cents: 5.0, breath: 0.0, ..Voicing::default() }, &phrase, 44100.0, 120.0);
        let inter: Vec<f32> = x.iter().flat_map(|v| [*v, *v]).collect();
        let path = d.join("alto voice.wav");
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(&path).unwrap(), 44100, &inter).unwrap();
        let (sh, p, _) = shared();
        let got = sh.voice_from_file(&path).unwrap();
        assert_eq!(got.name, "alto voice");
        assert!(got.v.shift > 2.0, "shift {}", got.v.shift);
        assert!(p.read().unwrap().contains("name = alto voice"));
        assert!(sh.voice_from_file(&d.join("nope.wav")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_defaults_have_the_expected_controls() {
        assert_eq!(VoiceParams::default().param_map().len(), 7);
        assert_eq!(Harmony::Triad.intervals(), [Some(4), Some(7)]);
    }
}
