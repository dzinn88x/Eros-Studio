// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Extract stems (Demucs AI): a playlist track is rendered to a stereo file (the export's path, so hosted instruments
//! and effects play), split into Vocals, Drums, Bass and Other by a Demucs `.onnx` model on a thread of its own
//! (`os-stems`, pure Rust), and the track becomes a group: four tracks under it, each with its stem as a clip at the
//! start of the song and a mixer track of its own, and the clips of the track itself muted. The model is looked for in
//! `<data folder>/models/htdemucs.onnx`; if it is not there a file picker asks for it and a copy is kept there.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};

use crate::app::{App, State};
use crate::control::command::{ClipIn, Command};
use crate::playlist::{clips, file_safe, render_dir, render_job, Render};

/// The order the stems go under the group (the model gives drums, bass, other, vocals).
const ORDER: [&str; 4] = ["Vocals", "Drums", "Bass", "Other"];

/// A separation running on its thread.
pub struct Job {
    rx: mpsc::Receiver<Result<Vec<PathBuf>, String>>,
    pct: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
    track: u16,
    last: u32,
}

fn models_dir(s: &State) -> PathBuf {
    crate::data_folder_ui::folder(s).or_else(crate::user_dir::theme_dir).unwrap_or_else(std::env::temp_dir)
}

fn stems_root(s: &State) -> PathBuf {
    render_dir(s).with_file_name("Stems")
}

/// Extract stems of playlist track `track` (0-based).
pub fn start(app: &mut App, track: u16) -> String {
    if app.state.session.export.is_some() || app.stems.is_some() {
        return "Stems: another render or separation is running".into();
    }
    let s = &app.state;
    if !clips(&s.session).iter().any(|c| c.track == track && !c.muted) {
        return "Stems: the track has no clips to separate".into();
    }
    if !os_stems::default_model(&models_dir(s)).is_file() {
        app.stems_wait = Some(track);
        let dlg = crate::filedlg::FileDlg::new(crate::filedlg::Mode::Open, "Demucs model (.onnx)", "stems_model", crate::dialog::Then::StemsModel)
            .filter("ONNX model", &["onnx"])
            .start(None);
        app.file_dialog(dlg);
        return "Stems: choose the Demucs .onnx model (htdemucs)".into();
    }
    render(app, track)
}

/// The model file was picked: it is copied where it is looked for, and the waiting track goes on.
pub fn model_chosen(app: &mut App, file: PathBuf) -> String {
    let dest = os_stems::default_model(&models_dir(&app.state));
    let copied = dest.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::copy(&file, &dest).map(|_| ()));
    if let Err(e) = copied {
        app.stems_wait = None;
        return format!("Stems: {}: {e}", dest.display());
    }
    match app.stems_wait.take() {
        Some(t) => render(app, t),
        None => "Stems: model kept".into(),
    }
}

fn render(app: &mut App, track: u16) -> String {
    let s = &app.state;
    let mine: Vec<_> = clips(&s.session).iter().filter(|c| c.track == track && !c.muted).copied().collect();
    let Some(end) = mine.iter().map(|c| c.end()).max() else { return "Stems: the track has no clips to separate".into() };
    let name = file_safe(&crate::edit::playlist::track_name(&s.session, track));
    let dir = stems_root(s).join(&name);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return format!("Stems: {e}");
    }
    let job = render_job(s, &dir, "_mix", end, false);
    let mut p = crate::rack::play_project(s);
    if let Some(arr) = p.arrangement_mut() {
        arr.clips = mine;
        for t in &mut arr.tracks {
            t.enabled = true;
        }
    }
    app.playlist_render = Some(Render::Stems { track, dir });
    app.start_export_of(job, p, true);
    "Stems: rendering the track...".into()
}

/// The render of the track is done: the separation starts on its thread.
pub fn rendered(app: &mut App, track: u16, dir: PathBuf, result: Result<Vec<PathBuf>, String>) -> String {
    let mix = match result {
        Ok(f) => match f.into_iter().next() {
            Some(m) => m,
            None => return "Stems: no file was written".into(),
        },
        Err(e) => return format!("Stems: {e}"),
    };
    let model = os_stems::default_model(&models_dir(&app.state));
    let (tx, rx) = mpsc::channel();
    let (pct, cancel) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)));
    let (p2, c2) = (pct.clone(), cancel.clone());
    std::thread::spawn(move || {
        let _ = tx.send(work(&model, &mix, &dir, &p2, &c2));
    });
    app.stems = Some(Job { rx, pct, cancel, track, last: u32::MAX });
    "Stems: separating (0%)...".into()
}

/// On the thread: the mix is read, split and each stem written next to it as `<Name>.wav`.
fn work(model: &Path, mix: &Path, dir: &Path, pct: &AtomicU32, cancel: &AtomicBool) -> Result<Vec<PathBuf>, String> {
    let sample = os_engine::sample::load(mix).map_err(|e| format!("{}: {e}", mix.display()))?;
    let m = os_stems::Model::load(model)?;
    let out = os_stems::separate(&m, &sample.left, &sample.right, sample.rate, |p| {
        pct.store((p * 1000.0) as u32, Ordering::Relaxed);
        !cancel.load(Ordering::Relaxed)
    })?;
    let mut files = Vec::new();
    for want in ORDER {
        let Some(i) = os_stems::NAMES.iter().position(|n| *n == want) else { continue };
        let Some((l, r)) = out.get(i) else { continue };
        let inter: Vec<f32> = l.iter().zip(r).flat_map(|(a, b)| [*a, *b]).collect();
        let path = dir.join(format!("{want}.wav"));
        let mut f = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        os_engine::wav::write_f32_stereo(&mut f, sample.rate, &inter).map_err(|e| format!("{}: {e}", path.display()))?;
        files.push(path);
    }
    let _ = std::fs::remove_file(mix);
    Ok(files)
}

/// Each tick: the percentage while it runs, the group when it is done.
pub fn tick(app: &mut App) {
    let Some(job) = app.stems.as_mut() else { return };
    match job.rx.try_recv() {
        Ok(result) => {
            let track = job.track;
            app.stems = None;
            let m = match result {
                Ok(files) => apply(&mut app.state, track, &files),
                Err(e) if e == "cancelled" => "Stems: cancelled".into(),
                Err(e) => format!("Stems: {e}"),
            };
            app.state.message = Some(m);
            app.invalidate();
        }
        Err(mpsc::TryRecvError::Empty) => {
            let p = job.pct.load(Ordering::Relaxed) / 10;
            if p != job.last {
                job.last = p;
                app.state.message = Some(format!("Stems: separating ({p}%)..."));
                app.invalidate();
            }
        }
        Err(mpsc::TryRecvError::Disconnected) => {
            app.stems = None;
            app.state.message = Some("Stems: the separation stopped without an answer".into());
            app.invalidate();
        }
    }
}

/// The track becomes a group: four tracks under it (Vocals, Drums, Bass, Other), each with its stem from the start of
/// the song and a mixer track of its own; the track's own clips are muted. One undo step.
pub fn apply(s: &mut State, track: u16, files: &[PathBuf]) -> String {
    if files.is_empty() {
        return "Stems: the model gave no stems".into();
    }
    crate::mixer::track_ids(s);
    crate::playlist::clip_ids(s);
    let p = &s.session.project;
    let list = clips(&s.session)
        .iter()
        .map(|x| {
            let mut c = ClipIn::of(x, p);
            if x.track == track {
                c.muted = Some(true);
            }
            c
        })
        .collect();
    let t1 = track + 1;
    let mut cmds = vec![Command::SetClips { clips: list }];
    cmds.extend((0..files.len()).map(|_| Command::InsertPlaylistTrack { at: t1 + 1 }));
    for (k, f) in files.iter().enumerate() {
        let mut c = Command::set_playlist_track(t1 + 1 + k as u16);
        if let Command::SetPlaylistTrack { name, grouped, .. } = &mut c {
            *name = f.file_stem().map(|n| n.to_string_lossy().into_owned());
            *grouped = Some(true);
        }
        cmds.push(c);
    }
    for (k, f) in files.iter().enumerate() {
        cmds.push(Command::AddAudioClip { path: f.to_string_lossy().into_owned(), track: t1 + 1 + k as u16, position: 0, mixer: None });
    }
    if let Err(e) = crate::control_ui::command(s, "Extract stems", None, cmds) {
        return format!("Stems: {e}");
    }
    // A bus the track already has gets the stems routed through it.
    let routed = crate::track_links::audio_mixer(&s.session, track).filter(|&m| m > 0).is_some();
    if routed {
        let _ = crate::group_mix::route(s, track);
    }
    format!("Stems: {} tracks under \"{}\"{}", files.len(), crate::edit::playlist::track_name(&s.session, track), if routed { ", routed through its bus" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(path: &Path, n: usize, v: f32) {
        let data: Vec<f32> = (0..n).flat_map(|i| { let x = (i as f32 * 0.05).sin() * v; [x, x] }).collect();
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(path).unwrap(), 44100, &data).unwrap();
    }

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("eros-stems-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_work_writes_one_file_per_stem_the_model_knows() {
        let d = dir("work");
        let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("../os-stems/tests/data/split.onnx");
        wav(&d.join("_mix.wav"), 20000, 0.5);
        let (pct, cancel) = (AtomicU32::new(0), AtomicBool::new(false));
        let files = work(&model, &d.join("_mix.wav"), &d, &pct, &cancel).unwrap();
        // The two-stem test model has the slots of Drums and Bass; Vocals and Other are not in it.
        let names: Vec<_> = files.iter().map(|f| f.file_stem().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["Drums", "Bass"]);
        assert!(!d.join("_mix.wav").exists(), "the mix goes");
        assert_eq!(pct.load(Ordering::Relaxed), 1000);
        let back = os_engine::sample::load(&files[0]).unwrap();
        assert_eq!(back.frames(), 20000);
        cancel.store(true, Ordering::Relaxed);
        wav(&d.join("_mix.wav"), 5000, 0.5);
        assert_eq!(work(&model, &d.join("_mix.wav"), &d, &pct, &cancel).unwrap_err(), "cancelled");
    }

    #[test]
    fn a_track_becomes_a_group_of_its_stems_and_undoes() {
        let d = dir("group");
        let Ok(_) = std::panic::catch_unwind(|| ()) else { return };
        let mut app = App::new(None);
        app.state.session.project = crate::locked::Locked::new(crate::projects::test_project());
        let mix = d.join("mix.wav");
        wav(&mix, 44100, 0.4);
        crate::control_ui::command(&mut app.state, "t", None, vec![Command::AddAudioClip { path: mix.to_string_lossy().into_owned(), track: 1, position: 0, mixer: None }]).unwrap();
        let orig = app.state.session.project.arrangement().unwrap().clips.iter().map(|c| c.track).collect::<Vec<_>>();
        assert_eq!(orig, [0], "the clip is on track 1");
        let tracks_before = app.state.session.project.arrangement().unwrap().tracks.len();
        let files: Vec<PathBuf> = ORDER.iter().map(|n| { let f = d.join(format!("{n}.wav")); wav(&f, 44100, 0.1); f }).collect();
        let m = apply(&mut app.state, 0, &files);
        assert!(m.starts_with("Stems: 4 tracks"), "{m}");
        let arr = app.state.session.project.arrangement().unwrap();
        assert_eq!(arr.tracks.len(), tracks_before);
        for (k, n) in ORDER.iter().enumerate() {
            assert_eq!(arr.tracks[1 + k].name.as_deref(), Some(*n));
            assert!(arr.tracks[1 + k].grouped, "{n}");
            assert!(arr.clips.iter().any(|c| c.track == 1 + k as u16 && c.position == 0 && !c.muted), "{n} has its clip");
        }
        assert!(!arr.tracks[0].grouped);
        assert!(arr.clips.iter().filter(|c| c.track == 0).all(|c| c.muted), "the original is muted");
        // The track was linked to a mixer track by its first clip, so the stems were routed through it: a step of its own.
        assert_eq!(crate::history_ui::undo(&mut app.state).as_deref(), Some("Route group to its bus"));
        assert_eq!(crate::history_ui::undo(&mut app.state).as_deref(), Some("Extract stems"));
        let arr = app.state.session.project.arrangement().unwrap();
        assert!(arr.clips.iter().all(|c| c.track == 0 && !c.muted), "undone: only the original, playing: {:?}", arr.clips.iter().map(|c| (c.track, c.muted)).collect::<Vec<_>>());
        assert!(!arr.tracks[1].grouped);
    }

    #[test]
    fn without_a_clip_or_a_model_it_says_so() {
        let mut app = App::new(None);
        app.state.session.project = crate::locked::Locked::new(crate::projects::test_project());
        assert!(start(&mut app, 0).contains("no clips"));
        assert!(app.stems.is_none() && app.stems_wait.is_none());
    }
}
