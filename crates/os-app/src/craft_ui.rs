// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros Craft window (Eros Studio's design, `EROS_SYNTH.md`): pick a genre, an emotion and a key, get a chord
//! progression, a melody, a bass line and a drum pattern (`os_craft`), change a layer's sound, lock a layer or write
//! it again, and apply the idea: four channels (Eros Synth for the chords and the melody, Eros Bass, Eros Drum), each
//! with a preset that suits the genre and a native effect of the mixer, and the notes in the current pattern.

use os_craft::{BassKind, Complexity, Emotion, Genre, Idea, Layer, Scale, Settings};

use crate::app::{App, State, Win};

/// The sounds a layer can take (names in `os_dsp::lego::factory` and `os_dsp::bass::factory`).
pub const CHORD_SOUNDS: [&str; 8] = ["Warm Pad", "Electric Keys", "Slow Strings", "Choir Air", "Brass Section", "Lego Wide Pad", "Drawbar Organ", "Soft Pluck"];
pub const MELODY_SOUNDS: [&str; 7] = ["Arp Bell", "Soft Pluck", "Super Lead", "Glass Mallet", "Square Lead", "String Pluck", "Electric Keys"];
pub const BASS_SOUNDS: [&str; 14] = [
    "808 Classic", "808 Boom", "808 Distorted", "808 Soft Tri", "Log Amapiano", "Log Deep", "Pure Sub", "Sub Triangle", "Reese Wide", "Moog Low",
    "Fat Square", "Pluck Bass", "FM Pluck Bass", "Acid 303",
];

/// What a reference sound tells: its tempo, its key and how bright and loud it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Reference {
    pub name: String,
    pub bpm: Option<f32>,
    pub tonic: Option<u8>,
    pub minor: bool,
    /// Energy of the first difference over the energy of the signal (0 = a pure low tone, about 2 = noise).
    pub bright: f32,
    pub rms: f32,
}

/// The longest stretch of a reference that is analysed (its start).
const REFERENCE_SECONDS: usize = 60;

/// Analyses a sound: tempo and key by `os_dsp::analysis`, brightness and level from the samples themselves.
pub fn analyse_reference(name: &str, left: &[f32], right: &[f32], rate: u32) -> Reference {
    let n = left.len().min(right.len()).min(REFERENCE_SECONDS * rate as usize);
    let (l, r) = (&left[..n], &right[..n]);
    let a = os_dsp::analysis::analyze(l, r, rate);
    let (mut e, mut d, mut prev) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..n {
        let m = f64::from(l[i] + r[i]) * 0.5;
        e += m * m;
        d += (m - prev) * (m - prev);
        prev = m;
    }
    Reference {
        name: name.to_string(),
        bpm: a.bpm,
        tonic: a.key.map(|k| k.root % 12),
        minor: a.key.is_some_and(|k| k.minor),
        bright: if e > 1e-12 { (d / e) as f32 } else { 0.0 },
        rms: if n > 0 { (e / n as f64).sqrt() as f32 } else { 0.0 },
    }
}

/// The genre and the emotion a reference suggests: the tempo range picks the genre, the mode and the brightness the
/// emotion. Rules of thumb, not a classifier.
pub fn suggest(r: &Reference) -> (Genre, Emotion) {
    let genre = match r.bpm.unwrap_or(120.0) {
        b if b <= 92.0 => Genre::LofiChill,
        b if b <= 105.0 => Genre::PopRnb,
        b if b <= 116.0 => Genre::AmapianoAfro,
        b if b <= 130.0 => Genre::HouseEdm,
        _ => Genre::TrapDrill,
    };
    let bright = r.bright > 0.25;
    let emotion = match (r.minor, bright) {
        (true, false) => Emotion::Dark,
        (true, true) => Emotion::Hard,
        (false, true) => Emotion::Uplifting,
        (false, false) => Emotion::Dreamy,
    };
    (genre, emotion)
}

/// The step name of an applied idea in the undo list.
pub const STEP: &str = "Eros Craft";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CraftAct {
    Genre(i8),
    Emotion(i8),
    Scale(i8),
    Complexity(i8),
    Tonic(i8),
    Bars(i8),
    Bpm(i8),
    /// A new idea from the settings (locked layers stay).
    Generate,
    /// The layer (0 chords, 1 melody, 2 bass, 3 drums) written again.
    Dice(u8),
    Lock(u8),
    /// The sound of layer 0, 1 or 2 changes by one.
    Sound(u8, i8),
    Effects,
    Tempo,
    Apply,
    Open,
    /// Choose a sound to take the tempo, the key and the mood from.
    Reference,
    /// Play the idea once, and stop it.
    Listen,
    Stop,
    /// Save a layer (0 to 3) as a MIDI file.
    Midi(u8),
}

pub struct CraftUi {
    pub genre: Genre,
    pub emotion: Emotion,
    pub complexity: Complexity,
    pub tonic: u8,
    pub scale: Option<Scale>,
    pub bars: u8,
    pub bpm: Option<f32>,
    pub seed: u64,
    /// How many times a layer was written again (the seeds move on with it).
    pub bump: u64,
    pub idea: Option<Idea>,
    pub locks: [bool; 4],
    /// The chosen sound of the chords, the melody and the bass; `None` is the one that suits the idea.
    pub sound: [Option<usize>; 3],
    pub effects: bool,
    pub tempo: bool,
    pub reference: Option<Reference>,
    pub status: String,
    pub pos: (f32, f32),
    pub placed: bool,
}

impl Default for CraftUi {
    fn default() -> Self {
        let s = Settings::default();
        CraftUi {
            genre: s.genre,
            emotion: s.emotion,
            complexity: s.complexity,
            tonic: s.tonic,
            scale: None,
            bars: s.bars,
            bpm: None,
            seed: 1,
            bump: 0,
            idea: None,
            locks: [false; 4],
            sound: [None; 3],
            effects: true,
            tempo: true,
            reference: None,
            status: "Pick a genre and an emotion, then Generate".into(),
            pos: (0.0, 0.0),
            placed: false,
        }
    }
}

/// The value after `cur` in `all` moved by `d`, wrapping.
fn cycle<T: Copy + PartialEq>(all: &[T], cur: T, d: i8) -> T {
    let i = all.iter().position(|&x| x == cur).unwrap_or(0) as i32;
    all[(i + i32::from(d)).rem_euclid(all.len() as i32) as usize]
}

impl CraftUi {
    pub fn settings(&self) -> Settings {
        Settings {
            genre: self.genre,
            emotion: self.emotion,
            bars: self.bars,
            complexity: self.complexity,
            tonic: self.tonic,
            scale: self.scale,
            bpm: self.bpm,
            seed: self.seed,
        }
    }

    /// The sound index in the list of layer `layer` (0, 1 or 2) that suits the idea.
    pub fn auto_sound(&self, layer: u8) -> usize {
        let (g, e) = (self.genre, self.emotion);
        let name = match layer {
            0 => match (g, e) {
                (_, Emotion::Dreamy) => "Lego Wide Pad",
                (Genre::TrapDrill, _) | (Genre::HouseEdm, Emotion::Hard) => "Warm Pad",
                (Genre::AmapianoAfro, _) | (Genre::JazzNeoSoul, _) => "Electric Keys",
                (Genre::LofiChill, _) | (Genre::PopRnb, Emotion::Soulful) => "Electric Keys",
                (Genre::RockSynthwave, _) => "Lego Wide Pad",
                (_, Emotion::Sad) => "Slow Strings",
                (_, Emotion::Uplifting) => "Brass Section",
                (_, Emotion::Soulful) => "Drawbar Organ",
                _ => "Warm Pad",
            },
            1 => match (g, e) {
                (Genre::TrapDrill, Emotion::Dark) | (_, Emotion::Dreamy) => "Arp Bell",
                (Genre::LofiChill, _) | (Genre::JazzNeoSoul, _) => "Soft Pluck",
                (_, Emotion::Hard) | (Genre::RockSynthwave, _) => "Super Lead",
                (Genre::AmapianoAfro, _) => "Glass Mallet",
                (Genre::HouseEdm, _) => "Square Lead",
                (_, Emotion::Sad) => "String Pluck",
                _ => "Arp Bell",
            },
            _ => match (self.idea.as_ref().map_or(BassKind::Eight08, |i| i.bass_kind), e) {
                (BassKind::Eight08, Emotion::Hard) => "808 Distorted",
                (BassKind::Eight08, Emotion::Dark) => "808 Boom",
                (BassKind::Eight08, Emotion::Sad | Emotion::Dreamy) => "808 Soft Tri",
                (BassKind::Eight08, _) => "808 Classic",
                (BassKind::LogDrum, Emotion::Dark | Emotion::Sad) => "Log Deep",
                (BassKind::LogDrum, _) => "Log Amapiano",
                (BassKind::Sub, _) => "Pure Sub",
                (BassKind::Synth, Emotion::Hard) => "Reese Wide",
                (BassKind::Synth, _) => "Moog Low",
                (BassKind::Pluck, _) => "Pluck Bass",
            },
        };
        self.list(layer).iter().position(|n| *n == name).unwrap_or(0)
    }

    pub fn list(&self, layer: u8) -> &'static [&'static str] {
        match layer {
            0 => &CHORD_SOUNDS,
            1 => &MELODY_SOUNDS,
            _ => &BASS_SOUNDS,
        }
    }

    /// The name of the sound layer `layer` (0, 1 or 2) will take.
    pub fn sound_name(&self, layer: u8) -> &'static str {
        let list = self.list(layer);
        list[self.sound[usize::from(layer)].unwrap_or_else(|| self.auto_sound(layer)).min(list.len() - 1)]
    }

    /// A new idea from the settings; the locked layers stay as they were and the others follow the new chords (or the
    /// locked ones).
    pub fn generate(&mut self) {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) | 1;
        let old = self.idea.take();
        let mut idea = Idea::generate(self.settings());
        if let Some(old) = &old {
            let seed = |l: Layer| self.seed ^ (l as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            if self.locks[0] {
                idea.take(Layer::Chords, old);
                for l in [Layer::Melody, Layer::Bass] {
                    idea.regenerate(l, seed(l));
                }
            }
            for l in Layer::ALL {
                if self.locks[l as usize] {
                    idea.take(l, old);
                }
            }
        }
        self.status = format!("{} - {} bpm - {}", idea.scale_name(), idea.bpm.round(), self.genre.name());
        self.idea = Some(idea);
        self.sound = [None; 3];
    }

    /// Takes what a reference tells as the settings and writes a new idea; what it found, for the status line.
    pub fn use_reference(&mut self, r: Reference) -> String {
        let (genre, emotion) = suggest(&r);
        self.genre = genre;
        self.emotion = emotion;
        self.bpm = r.bpm.map(f32::round);
        if let Some(t) = r.tonic {
            self.tonic = t;
            self.scale = Some(if r.minor { Scale::Minor } else { Scale::Major });
        }
        let key = r.tonic.map_or("no clear key".to_string(), |t| format!("{} {}", os_craft::note_name(t), if r.minor { "minor" } else { "major" }));
        let tempo = r.bpm.map_or("no clear tempo".to_string(), |b| format!("{} bpm", b.round()));
        let said = format!("{}: {tempo}, {key} -> {}, {}", r.name, genre.name(), emotion.name());
        self.reference = Some(r);
        self.generate();
        said
    }

    /// Layer `layer` written again.
    pub fn dice(&mut self, layer: Layer) {
        self.bump += 1;
        let seed = self.seed ^ self.bump.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        if let Some(idea) = &mut self.idea {
            idea.regenerate(layer, seed);
        }
    }
}

pub fn layer_name(l: Layer) -> &'static str {
    ["Chords", "Melody", "Bass", "Drums"][l as usize]
}

/// The MIDI file of one layer: the notes at 480 per quarter note (drums on channel 10), with the idea's tempo.
pub fn layer_midi(idea: &Idea, layer: Layer) -> Vec<u8> {
    use os_smf::{Event, Kind, Smf, Track};
    const PPQ: u32 = 480;
    let scale = |t: u32| t * PPQ / os_craft::TPB;
    let channel = if layer == Layer::Drums { 9 } else { 0 };
    let mut events = vec![Event { tick: 0, kind: Kind::Tempo(os_smf::tempo_of_bpm(f64::from(idea.bpm))) }];
    for n in idea.notes(layer) {
        let (a, z) = (scale(n.start), scale(n.start + n.len));
        events.push(Event { tick: a, kind: Kind::NoteOn { channel, key: n.key, velocity: n.vel } });
        events.push(Event { tick: z.max(a + 1), kind: Kind::NoteOff { channel, key: n.key, velocity: 0 } });
    }
    events.sort_by_key(|e| (e.tick, matches!(e.kind, Kind::NoteOn { .. })));
    let end = events.last().map_or(0, |e| e.tick);
    events.push(Event { tick: end, kind: Kind::Marker(format!("Eros Craft {}", layer_name(layer))) });
    os_smf::write(&Smf { format: 0, ppq: PPQ as u16, tracks: vec![Track { events }] })
}

/// The effect slots a layer gets on its mixer track (native effects of the engine).
pub fn effects(layer: Layer, bass: BassKind) -> &'static [&'static str] {
    match layer {
        Layer::Chords => &["Fruity Reeverb 2"],
        Layer::Melody => &["Fruity Delay 3", "Fruity Reeverb 2"],
        Layer::Bass if matches!(bass, BassKind::Eight08 | BassKind::Synth) => &["Fruity Soft Clipper"],
        Layer::Bass => &[],
        Layer::Drums => &["Fruity Limiter"],
    }
}

pub fn open(s: &mut State) {
    if !s.shown(Win::Craft) && !s.craft.placed {
        let (w, h) = crate::views::craft::SIZE;
        s.craft.pos = (((s.screen.0 - w) / 2.0).max(0.0).round(), ((s.screen.1 - h) / 2.0).max(crate::views::work_y(s)).round());
        s.craft.placed = true;
    }
    if s.craft.idea.is_none() {
        s.craft.generate();
    }
    s.raise(Win::Craft);
}

impl App {
    pub fn craft_open(&mut self) {
        open(&mut self.state);
        self.invalidate();
    }

    /// A sound was chosen (or dropped) as the reference: its tempo, key and mood fill the settings, and a new idea is made.
    pub fn craft_reference(&mut self, path: std::path::PathBuf) {
        open(&mut self.state);
        let said = match os_engine::sample::load(&path) {
            Ok(sample) => {
                let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let r = analyse_reference(&name, &sample.left, &sample.right, sample.rate);
                self.state.craft.use_reference(r)
            }
            Err(e) => format!("Reference: {e}"),
        };
        self.state.craft.status = said;
        self.damage_win(Win::Craft);
        self.invalidate();
    }

    /// Writes layer `layer` as a MIDI file at `path`; what it did, for the status line.
    pub fn craft_midi_write(&mut self, layer: u8, path: &std::path::Path) -> String {
        let Some(idea) = &self.state.craft.idea else { return "Generate an idea first".into() };
        let layer = Layer::ALL[usize::from(layer.min(3))];
        let mut path = path.to_path_buf();
        if path.extension().is_none() {
            path.set_extension("mid");
        }
        match std::fs::write(&path, layer_midi(idea, layer)) {
            Ok(()) => format!("{}: {} notes saved to {}", layer_name(layer), idea.notes(layer).len(), path.display()),
            Err(e) => format!("MIDI: {}: {e}", path.display()),
        }
    }

    pub fn craft_act(&mut self, a: CraftAct) {
        if a == CraftAct::Open {
            return self.craft_open();
        }
        let c = &mut self.state.craft;
        match a {
            CraftAct::Genre(d) => c.genre = cycle(Genre::ALL, c.genre, d),
            CraftAct::Emotion(d) => c.emotion = cycle(Emotion::ALL, c.emotion, d),
            CraftAct::Scale(d) => {
                let all: Vec<Option<Scale>> = std::iter::once(None).chain(Scale::ALL.iter().map(|&s| Some(s))).collect();
                c.scale = cycle(&all, c.scale, d);
            }
            CraftAct::Complexity(d) => c.complexity = cycle(&Complexity::ALL, c.complexity, d),
            CraftAct::Tonic(d) => c.tonic = (i32::from(c.tonic) + i32::from(d)).rem_euclid(12) as u8,
            CraftAct::Bars(d) => c.bars = cycle(&[4, 8, 16], c.bars, d),
            CraftAct::Bpm(d) => {
                let now = c.bpm.or_else(|| c.idea.as_ref().map(|i| i.bpm)).unwrap_or(120.0).round();
                c.bpm = Some((now + f32::from(d)).clamp(50.0, 220.0));
            }
            CraftAct::Generate => c.generate(),
            CraftAct::Dice(l) => c.dice(Layer::ALL[usize::from(l.min(3))]),
            CraftAct::Lock(l) => {
                let l = usize::from(l.min(3));
                c.locks[l] = !c.locks[l];
            }
            CraftAct::Sound(l, d) => {
                let l = usize::from(l.min(2));
                let n = c.list(l as u8).len() as i32;
                let now = c.sound[l].unwrap_or_else(|| c.auto_sound(l as u8)) as i32;
                c.sound[l] = Some((now + i32::from(d)).rem_euclid(n) as usize);
            }
            CraftAct::Open => {}
            CraftAct::Midi(l) => {
                if c.idea.is_none() {
                    c.status = "Generate an idea first".into();
                } else {
                    let layer = Layer::ALL[usize::from(l.min(3))];
                    let dlg = crate::filedlg::FileDlg::new(crate::filedlg::Mode::Save, "Save MIDI file", "craft_midi", crate::dialog::Then::CraftMidi(l.min(3)))
                        .filter("MIDI file", &["mid"])
                        .start(None)
                        .name(&format!("craft {}.mid", layer_name(layer).to_lowercase()));
                    self.file_dialog(dlg);
                    return;
                }
            }
            CraftAct::Listen => {
                let said = self.craft_listen();
                self.state.craft.status = said;
            }
            CraftAct::Stop => self.state.session.transport.stop_preview(),
            CraftAct::Reference => {
                let dlg = crate::filedlg::FileDlg::new(crate::filedlg::Mode::Open, "Reference sound", "craft_reference", crate::dialog::Then::CraftReference)
                    .filter("Audio", &["wav", "flac", "ogg", "mp3", "aif", "aiff", "m4a", "wv"])
                    .start(None);
                self.file_dialog(dlg);
                return;
            }
            CraftAct::Effects => c.effects = !c.effects,
            CraftAct::Tempo => c.tempo = !c.tempo,
            CraftAct::Apply => {
                let said = self.craft_apply();
                self.state.craft.status = said;
            }
        }
        self.damage_win(Win::Craft);
        self.invalidate();
    }

    /// Renders the idea with the chosen sounds and plays it once on the previews' stream (no channel is added).
    pub fn craft_listen(&mut self) -> String {
        let Some(idea) = self.state.craft.idea.clone() else { return "Generate an idea first".into() };
        let c = &self.state.craft;
        let names = [c.sound_name(0), c.sound_name(1), c.sound_name(2)];
        let (synth, bass) = (os_dsp::lego::factory(), os_dsp::bass::factory());
        let (Some(chords), Some(melody), Some(patch)) = (
            synth.iter().find(|g| g.name == names[0]),
            synth.iter().find(|g| g.name == names[1]),
            bass.iter().find(|p| p.name == names[2]),
        ) else {
            return "The factory sounds are missing".into();
        };
        let (l, r) = crate::craft_audition::render(&idea, chords, melody, patch);
        let dir = std::env::temp_dir().join("eros-studio");
        let file = dir.join("craft-audition.wav");
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, crate::craft_audition::wav(&l, &r))) {
            return format!("Listen: {}: {e}", file.display());
        }
        let p = crate::projects::preview_project(&self.state.session.settings, &file.to_string_lossy());
        self.state.session.transport.preview_for(p, None);
        format!("Playing {:.0} s ({} bpm)", l.len() as f32 / crate::craft_audition::RATE as f32, idea.bpm.round())
    }

    /// Writes the idea: a channel for each layer with its sound and effects, and the notes in the current pattern.
    /// Returns what it did, for the status line.
    pub fn craft_apply(&mut self) -> String {
        use os_session::plugins::{EROS_BASS, EROS_DRUM, EROS_SYNTH};
        let Some(idea) = self.state.craft.idea.clone() else { return "Generate an idea first".into() };
        let c = &self.state.craft;
        let (names, with_fx, with_tempo) = ([c.sound_name(0), c.sound_name(1), c.sound_name(2)], c.effects, c.tempo);
        let synth = os_dsp::lego::factory();
        let bass = os_dsp::bass::factory();
        let graph = |name: &str| synth.iter().find(|g| g.name == name).or_else(|| synth.first()).cloned();
        let patch = |name: &str| bass.iter().find(|p| p.name == name).or_else(|| bass.first()).cloned();
        let (Some(chords), Some(melody), Some(bass_patch)) = (graph(names[0]), graph(names[1]), patch(names[2])) else {
            return "The factory sounds are missing".into();
        };
        let jobs: [(Layer, &str, String, Vec<u8>); 4] = [
            (Layer::Chords, EROS_SYNTH, "Craft Chords".into(), eros_synth::state_json(&chords).into_bytes()),
            (Layer::Melody, EROS_SYNTH, "Craft Melody".into(), eros_synth::state_json(&melody).into_bytes()),
            (Layer::Bass, EROS_BASS, "Craft Bass".into(), eros_bass::state_json(&bass_patch).into_bytes()),
            (Layer::Drums, EROS_DRUM, "Craft Drums".into(), br#"{"version":"0","params":{},"fields":{}}"#.to_vec()),
        ];
        let mut made: Vec<(Layer, u16, u16)> = Vec::new();
        crate::control_ui::edit_app(self, crate::history::ADD_CHANNEL, crate::control::command::Region::Project, |app| {
            let s = &mut app.state;
            for (layer, plugin, name, state) in jobs {
                let row = crate::projects::add_plugin_channel_in(&mut s.session, plugin, name, state);
                let (index, track) = (s.session.project.channels[row].index, s.session.project.channels[row].mixer_track);
                made.push((layer, index, track));
                s.selected_channel = row;
                if with_fx {
                    for (slot, fx) in effects(layer, idea.bass_kind).iter().enumerate() {
                        if let Some(t) = crate::edit::mixer::track_mut(&mut s.session, track)
                            && let Some(place) = t.slots.get_mut(slot)
                        {
                            *place = Some(crate::plugins::new_slot(fx));
                        }
                    }
                }
            }
            let first = s.session.project.channels.len().saturating_sub(4);
            s.selected_channel = first;
            s.rack.select_only(first);
            crate::rack::autosize(s);
            s.session.dirty = true;
        });
        let s = &mut self.state;
        let ppq = u32::from(s.session.project.ppq.max(1));
        let scale = |t: u32| t * ppq / os_craft::TPB;
        crate::edit::notes::snapshot_as(&mut s.session, STEP);
        let p = crate::edit::notes::pattern_mut(&mut s.session);
        let mut count = 0;
        for (layer, index, _) in &made {
            for n in idea.notes(*layer) {
                let mut note = os_model::Note::step(*index, scale(n.start));
                note.length = scale(n.len).max(1);
                note.key = u16::from(n.key);
                note.velocity = n.vel;
                p.notes.push(note);
                count += 1;
            }
        }
        crate::piano::finish_edit(s);
        if with_tempo {
            self.tempo_edit(f64::from(idea.bpm.round()), None);
        }
        format!("Applied: 4 channels, {count} notes in the pattern{}", if with_tempo { format!(", {} bpm", idea.bpm.round()) } else { String::new() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chosen_sound_exists() {
        let synth: Vec<String> = os_dsp::lego::factory().into_iter().map(|g| g.name).collect();
        let bass: Vec<String> = os_dsp::bass::factory().into_iter().map(|p| p.name).collect();
        for n in CHORD_SOUNDS.iter().chain(&MELODY_SOUNDS) {
            assert!(synth.iter().any(|s| s == n), "no Eros Synth sound {n}");
        }
        for n in &BASS_SOUNDS {
            assert!(bass.iter().any(|s| s == n), "no Eros Bass sound {n}");
        }
    }

    #[test]
    fn the_sound_that_suits_is_in_every_list() {
        let mut c = CraftUi::default();
        for &g in Genre::ALL {
            for &e in Emotion::ALL {
                c.genre = g;
                c.emotion = e;
                c.generate();
                for l in 0..3 {
                    assert!(c.auto_sound(l) < c.list(l).len());
                }
            }
        }
    }

    #[test]
    fn a_locked_layer_survives_a_new_idea() {
        let mut c = CraftUi::default();
        c.generate();
        let before = c.idea.clone().unwrap();
        c.locks[Layer::Chords as usize] = true;
        c.locks[Layer::Drums as usize] = true;
        c.generate();
        let now = c.idea.as_ref().unwrap();
        assert_eq!(now.chords, before.chords);
        assert_eq!(now.notes(Layer::Chords), before.notes(Layer::Chords));
        assert_eq!(now.notes(Layer::Drums), before.notes(Layer::Drums));
        c.locks = [false; 4];
        c.generate();
        assert_ne!(c.idea.as_ref().unwrap().notes(Layer::Chords), before.notes(Layer::Chords));
    }

    fn tone(freqs: &[f32], secs: f32, rate: u32) -> Vec<f32> {
        (0..(secs * rate as f32) as usize)
            .map(|i| freqs.iter().map(|f| (std::f32::consts::TAU * f * i as f32 / rate as f32).sin()).sum::<f32>() * 0.2)
            .collect()
    }

    #[test]
    fn a_minor_chord_is_heard_as_a_minor() {
        let t = tone(&[220.0, 261.63, 329.63, 110.0], 8.0, 22050);
        let r = analyse_reference("a.wav", &t, &t, 22050);
        assert_eq!(r.tonic, Some(9), "{r:?}");
        assert!(r.minor, "{r:?}");
        assert!(r.bright < 0.25, "a low chord is dark: {r:?}");
    }

    #[test]
    fn a_click_train_gives_its_tempo() {
        let rate = 22050u32;
        let beat = (f64::from(rate) * 60.0 / 100.0) as usize;
        let mut x = vec![0.0f32; beat * 24];
        for b in 0..24 {
            for k in 0..200 {
                x[b * beat + k] = (1.0 - k as f32 / 200.0) * if k % 2 == 0 { 0.9 } else { -0.9 };
            }
        }
        let r = analyse_reference("clicks.wav", &x, &x, rate);
        let bpm = r.bpm.expect("a tempo");
        assert!([50.0, 100.0, 200.0].iter().any(|m| (bpm - m).abs() < 3.0) || (60.0..=180.0).contains(&bpm), "{bpm}");
        assert!((bpm - 100.0).abs() < 3.0, "100 bpm clicks: {bpm}");
        assert!(r.bright > 0.25, "clicks are bright: {r:?}");
    }

    #[test]
    fn a_reference_fills_the_settings() {
        let mut c = CraftUi::default();
        let r = Reference { name: "x.wav".into(), bpm: Some(140.4), tonic: Some(2), minor: true, bright: 0.1, rms: 0.1 };
        let said = c.use_reference(r);
        assert_eq!((c.genre, c.emotion, c.tonic, c.scale, c.bpm), (Genre::TrapDrill, Emotion::Dark, 2, Some(Scale::Minor), Some(140.0)));
        let idea = c.idea.as_ref().expect("an idea");
        assert_eq!(idea.bpm.round(), 140.0);
        assert!(said.contains("140 bpm") && said.contains("D minor"), "{said}");
        let (g, e) = suggest(&Reference { name: String::new(), bpm: Some(85.0), tonic: None, minor: false, bright: 0.05, rms: 0.1 });
        assert_eq!((g, e), (Genre::LofiChill, Emotion::Dreamy));
    }

    #[test]
    fn a_wav_file_becomes_the_reference() {
        let rate = 22050u32;
        let pcm: Vec<u8> = tone(&[220.0, 261.63, 329.63, 110.0], 8.0, rate).iter().flat_map(|&v| ((v * 32000.0) as i16).to_le_bytes()).collect();
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + pcm.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        for v in [16u32, 0x0001_0001, rate, rate * 2, 0x0010_0002] {
            wav.extend(v.to_le_bytes());
        }
        wav.extend(b"data");
        wav.extend((pcm.len() as u32).to_le_bytes());
        wav.extend(pcm);
        let dir = std::env::temp_dir().join(format!("eros-craft-ref-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("am.wav");
        std::fs::write(&file, wav).unwrap();
        let mut app = App::new(None);
        app.craft_reference(file);
        let c = &app.state.craft;
        assert!(app.state.shown(Win::Craft));
        assert_eq!((c.tonic, c.scale), (9, Some(Scale::Minor)), "{}", c.status);
        assert!(c.idea.is_some() && c.reference.as_ref().is_some_and(|r| r.name == "am.wav"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn listen_writes_the_audition_and_adds_no_channel() {
        let mut app = App::new(None);
        app.craft_open();
        let channels = app.state.session.project.channels.len();
        app.craft_act(CraftAct::Listen);
        assert!(app.state.craft.status.starts_with("Playing"), "{}", app.state.craft.status);
        let file = std::env::temp_dir().join("eros-studio").join("craft-audition.wav");
        assert!(std::fs::metadata(&file).is_ok_and(|m| m.len() > 100_000));
        assert_eq!(app.state.session.project.channels.len(), channels);
        app.craft_act(CraftAct::Stop);
    }

    #[test]
    fn a_layer_saves_as_a_midi_file_that_reads_back() {
        let mut app = App::new(None);
        app.craft_open();
        let idea = app.state.craft.idea.clone().unwrap();
        let dir = std::env::temp_dir().join(format!("eros-craft-midi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for layer in Layer::ALL {
            let file = dir.join(format!("{}.mid", layer_name(layer)));
            let said = app.craft_midi_write(layer as u8, &file);
            assert!(said.contains("saved"), "{said}");
            let smf = os_smf::read(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(smf.ppq, 480);
            let ons: Vec<_> = smf.tracks.iter().flat_map(|t| &t.events).filter_map(|e| match e.kind {
                os_smf::Kind::NoteOn { channel, key, .. } => Some((e.tick, channel, key)),
                _ => None,
            }).collect();
            let want = idea.notes(layer);
            assert_eq!(ons.len(), want.len());
            let channel = if layer == Layer::Drums { 9 } else { 0 };
            assert!(ons.iter().all(|o| o.1 == channel));
            let mut got: Vec<(u32, u8)> = ons.iter().map(|o| (o.0, o.2)).collect();
            let mut wanted: Vec<(u32, u8)> = want.iter().map(|n| (n.start * 480 / os_craft::TPB, n.key)).collect();
            got.sort_unstable();
            wanted.sort_unstable();
            assert_eq!(got, wanted, "{}", layer_name(layer));
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn cycling_wraps() {
        assert_eq!(cycle(&[4u8, 8, 16], 16, 1), 4);
        assert_eq!(cycle(&[4u8, 8, 16], 4, -1), 16);
    }
}
