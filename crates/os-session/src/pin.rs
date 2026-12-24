// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Pin to Eros Sampler: a channel that plays an instrument plug-in becomes an Eros Sampler channel that plays what the
//! plug-in sounds at C5. The session's side: the probe project to render (one C5 note of the channel, alone, without its
//! mixer track's effects) and the `.eaudio` file made from the render (root note C5, which is known: the probe note).
//! The interface renders the probe as an export does (`os-app/src/pin_ui.rs`).

use std::path::{Path, PathBuf};

use os_model::{Note, Project};

/// The undo step's name.
pub const STEP: &str = "Pin to Eros Sampler";
/// The folder, in the data folder, that keeps the captured sounds.
pub const FOLDER: &str = "Captured";
/// The note the probe plays: C5.
pub const ROOT: u8 = 60;
/// How long the probe note is held, in seconds; the release rings after it.
pub const HOLD_SECONDS: f64 = 3.0;

/// Why a channel can be pinned: it plays a plug-in (not a sampler, audio clip or automation clip).
pub fn can_pin(ch: &os_model::Channel) -> bool {
    ch.kind == os_model::ChannelKind::Plugin && ch.plugin.is_some()
}

/// A copy of `p` with a new pattern of one C5 note held for `HOLD_SECONDS` on channel `index`, and the channel's mixer
/// track's effects off (the sampler channel plays through them later, so they are not baked in). The pattern's number.
pub fn probe(p: &Project, index: u16, tempo: f64) -> Result<(Project, u16), String> {
    let ch = p.channels.iter().find(|c| c.index == index).ok_or("the channel is gone")?;
    if !can_pin(ch) {
        return Err("only a channel that plays a plug-in can be pinned".into());
    }
    let mut q = p.clone();
    let number = q.patterns.iter().map(|x| x.number).max().unwrap_or(0) + 1;
    let ppq = u32::from(q.ppq.max(1));
    let ticks = ((HOLD_SECONDS * tempo.max(1.0) / 60.0) * f64::from(ppq)).ceil() as u32;
    let mut pat = q.patterns.first().cloned().ok_or("the project has no pattern")?;
    pat.number = number;
    pat.name = Some("Pin probe".into());
    pat.id = os_model::Id::NONE;
    pat.controls.clear();
    pat.loops.clear();
    pat.length = Some(ticks.max(ppq));
    let mut note = Note::step(index, 0);
    note.length = ticks.max(1);
    note.key = u16::from(ROOT);
    pat.notes = vec![note];
    q.patterns.push(pat);
    if let Some(m) = q.mixer.iter_mut().find(|m| m.index == ch.mixer_track) {
        m.slots_enabled = false;
    }
    q.current_pattern = Some(number);
    Ok((q, number))
}

/// A name that is a file's (the characters a file name cannot hold become `_`).
fn safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_end_matches('.').trim_end().to_string();
    if s.is_empty() { "Captured".into() } else { s }
}

/// The `.eaudio` file for the render at `wav`, named `name`, in `dir` (made if missing; a name taken gets " #2"...):
/// the silence at the end is cut (what is under -80 dBFS), the root note is C5. Returns the file.
pub fn compile(wav: &Path, name: &str, dir: &Path) -> Result<PathBuf, String> {
    let mut s = os_engine::sample::load(wav).map_err(|e| format!("{}: {e}", wav.display()))?;
    let loud = |i: usize| s.left[i].abs().max(s.right[i].abs()) > 1.0e-4;
    let end = (0..s.frames()).rev().find(|&i| loud(i)).ok_or("the plug-in made no sound (is it loaded and does it have a sound?)")?;
    // A little past the last loud frame, so the end does not click.
    let end = (end + 256).min(s.frames());
    s.left.truncate(end);
    s.right.truncate(end);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stem = safe(name);
    let file = (1..).map(|k| if k == 1 { stem.clone() } else { format!("{stem} #{k}") }).map(|n| dir.join(format!("{n}.eaudio"))).find(|p| !p.exists()).unwrap_or_else(|| dir.join(format!("{stem}.eaudio")));
    let mut meta = os_engine::eaudio::Meta::new(&stem, s.rate, s.frames());
    meta.root_note = Some(ROOT);
    let bytes = os_engine::eaudio::encode(&s, &meta)?;
    std::fs::write(&file, bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plugin_channel_has_a_probe() {
        let p = crate::projects::test_project();
        let ch = p.channels.iter().find(|c| c.kind == os_model::ChannelKind::Sampler).expect("a sampler").index;
        assert!(probe(&p, ch, 120.0).is_err());
        assert!(probe(&p, 999, 120.0).is_err());
    }

    #[test]
    fn the_probe_is_one_c5_note_and_leaves_the_project_alone() {
        let mut p = crate::projects::test_project();
        let n = p.patterns.len();
        let row = 0;
        p.channels[row].kind = os_model::ChannelKind::Plugin;
        p.channels[row].plugin = Some("x.vst3".into());
        let (q, number) = probe(&p, p.channels[row].index, 120.0).unwrap();
        assert_eq!((p.patterns.len(), q.patterns.len()), (n, n + 1));
        let pat = q.pattern(number).unwrap();
        assert_eq!((pat.notes.len(), pat.notes[0].key, pat.notes[0].channel), (1, 60, p.channels[row].index));
        // 3 s at 120 BPM = 6 beats.
        assert_eq!(pat.notes[0].length, 6 * u32::from(p.ppq));
        let t = q.mixer.iter().find(|m| m.index == p.channels[row].mixer_track).unwrap();
        assert!(!t.slots_enabled);
    }

    #[test]
    fn a_render_becomes_an_eaudio_in_c5_without_its_silence() {
        let dir = std::env::temp_dir().join(format!("eros-pin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("r.wav");
        let tone: Vec<f32> = (0..44100).flat_map(|i| { let x = (i as f32 * 0.06).sin() * 0.5; [x, x] }).chain(std::iter::repeat_n(0.0, 2 * 20000)).collect();
        let mut f = std::fs::File::create(&wav).unwrap();
        os_engine::wav::write_f32_stereo(&mut f, 44100, &tone).unwrap();
        drop(f);
        let out = compile(&wav, "My: Lead", &dir.join(FOLDER)).unwrap();
        assert_eq!(out.file_name().unwrap(), "My_ Lead.eaudio");
        let (s, m) = os_engine::eaudio::decode(&std::fs::read(&out).unwrap()).unwrap();
        assert_eq!(m.root_note, Some(60));
        assert!((44100..44100 + 300).contains(&s.frames()), "{}", s.frames());
        // A second file of the name does not overwrite the first.
        assert_eq!(compile(&wav, "My: Lead", &dir.join(FOLDER)).unwrap().file_name().unwrap(), "My_ Lead #2.eaudio");
        // Silence is an answer, not a file.
        let quiet = dir.join("q.wav");
        let mut f = std::fs::File::create(&quiet).unwrap();
        os_engine::wav::write_f32_stereo(&mut f, 44100, &vec![0.0; 2000]).unwrap();
        drop(f);
        assert!(compile(&quiet, "Q", &dir.join(FOLDER)).unwrap_err().contains("no sound"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
