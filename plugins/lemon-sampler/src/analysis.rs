// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! **(Eros Studio)** The tempo and key of the loaded sample, found on a thread of their own when a file is loaded, so
//! neither the audio thread nor the editor waits for them. The results are kept by file path for the whole program:
//! the editor's Pitch and Time menus read them, and so does the host's title bar for the sampler's window.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use os_dsp::analysis::Analysis;
use os_engine::sample::Sample;

/// Where a file's analysis stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Analyzing,
    Done(Analysis),
}

fn registry() -> &'static Mutex<HashMap<String, State>> {
    static R: OnceLock<Mutex<HashMap<String, State>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// Starts analysing `path` on a background thread, unless it is analysed or being analysed. `sample` is the decoded
/// file when the caller has it (a file that plays from disk is decoded by the thread).
pub fn request(path: &str, sample: Option<Arc<Sample>>) {
    if path.is_empty() {
        return;
    }
    {
        let mut r = registry().lock().unwrap();
        if r.contains_key(path) {
            return;
        }
        r.insert(path.to_string(), State::Analyzing);
    }
    spawn(path.to_string(), sample);
}

/// Analyses `path` again (Detect Tempo): the old result stays shown until the new one is ready.
pub fn refresh(path: &str, sample: Option<Arc<Sample>>) {
    if path.is_empty() {
        return;
    }
    let was = registry().lock().unwrap().get(path).copied();
    if was == Some(State::Analyzing) {
        return;
    }
    registry().lock().unwrap().insert(path.to_string(), State::Analyzing);
    spawn(path.to_string(), sample);
}

fn run(path: String, sample: Option<Arc<Sample>>) {
    let result = sample
        // Decoded apart from the sample library (`load`, not `load_shared`): the analysis must not become the holder
        // of a file that the library tracks.
        .or_else(|| os_engine::sample::load(Path::new(&path)).ok().map(Arc::new))
        .map_or(Analysis { bpm: None, key: None }, |s| os_dsp::analysis::analyze(&s.left, &s.right, s.rate));
    registry().lock().unwrap().insert(path, State::Done(result));
}

fn spawn(path: String, sample: Option<Arc<Sample>>) {
    let (p, s) = (path.clone(), sample);
    // A thread that cannot start leaves nothing to wait for: the analysis is done, with nothing found.
    if std::thread::Builder::new().name("sampler-analysis".into()).spawn(move || run(p, s)).is_err() {
        registry().lock().unwrap().insert(path, State::Done(Analysis { bpm: None, key: None }));
    }
}

/// The file's analysis, if it was asked for.
pub fn get(path: &str) -> Option<State> {
    registry().lock().unwrap().get(path).copied()
}

/// The finished analysis of `path`.
pub fn done(path: &str) -> Option<Analysis> {
    match get(path)? {
        State::Done(a) => Some(a),
        State::Analyzing => None,
    }
}

/// "124.0 BPM · F# Minor", the parts that were found; `None` when neither was.
pub fn describe(a: &Analysis) -> Option<String> {
    match (a.bpm, a.key) {
        (Some(b), Some(k)) => Some(format!("{b:.1} BPM · {}", k.name())),
        (Some(b), None) => Some(format!("{b:.1} BPM")),
        (None, Some(k)) => Some(k.name()),
        (None, None) => None,
    }
}

/// The sampler window's title for the file at `path`: `Eros Sampler — Guitar_Loop.wav (124.0 BPM · F# Minor)`, with
/// `(Analyzing…)` while that runs, and no brackets when nothing was found.
pub fn window_title(path: &str) -> String {
    let name = Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
    let base = format!("{} — {name}", crate::NAME_SHOWN);
    match get(path) {
        Some(State::Analyzing) => format!("{base} (Analyzing…)"),
        Some(State::Done(a)) => describe(&a).map_or(base.clone(), |d| format!("{base} ({d})")),
        None => base,
    }
}

/// Tests: the result for `path`, as if it had been found.
#[doc(hidden)]
pub fn set_for_test(path: &str, a: Analysis) {
    registry().lock().unwrap().insert(path.to_string(), State::Done(a));
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_dsp::analysis::Key;

    #[test]
    fn titles_say_analyzing_then_tempo_and_key() {
        let path = "/music/Guitar_Loop.wav";
        assert_eq!(window_title(path), "Eros Sampler — Guitar_Loop.wav");
        registry().lock().unwrap().insert(path.into(), State::Analyzing);
        assert_eq!(window_title(path), "Eros Sampler — Guitar_Loop.wav (Analyzing…)");
        set_for_test(path, Analysis { bpm: Some(124.0), key: Some(Key { root: 6, minor: true }) });
        assert_eq!(window_title(path), "Eros Sampler — Guitar_Loop.wav (124.0 BPM · F# Minor)");
        set_for_test(path, Analysis { bpm: None, key: None });
        assert_eq!(window_title(path), "Eros Sampler — Guitar_Loop.wav");
    }

    /// A file is analysed on a thread of its own, once.
    #[test]
    fn a_requested_file_is_analysed_in_the_background() {
        let path = "test://silent-loop";
        let s = Arc::new(Sample { rate: 44100, left: vec![0.0; 88200], right: vec![0.0; 88200] });
        request(path, Some(s));
        for _ in 0..200 {
            if done(path).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // Silence: no key; the tempo is the whole-bars guess.
        assert_eq!(done(path), Some(Analysis { bpm: Some(120.0), key: None }));
    }
}
