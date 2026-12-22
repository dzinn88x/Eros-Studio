// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! The browser's tempo and key badges (Eros Studio's design, EROS_BROWSER): found for the selected sample on a thread of
//! its own, kept in memory and in a small file in the user folder, so a file seen before shows its badges at once.
//!
//! - An `.eaudio` file already holds them in its header (`os_engine::eaudio`); they are read from there.
//! - Any other audio file is decoded and analysed (`os_dsp::analysis`: onset strengths scored over 60..200 BPM for the
//!   tempo, a chromagram against the tonal profiles for the key).
//! - A sound shorter than `ONE_SHOT_SECS` is a one-shot: no tempo, a key only when it has a pitch.
//!
//! The cache is keyed by the file's path, length and modification time (not by a hash of its contents: reading every
//! file just to look it up would be slower than the analysis it saves), so a changed file is analysed again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// A sound shorter than this has no tempo.
pub const ONE_SHOT_SECS: f64 = 2.0;
const CACHE_FILE: &str = "browser-analysis.txt";
/// The most entries kept in the file (the newest ones).
const CACHE_MAX: usize = 4000;

/// What was found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    /// The tempo of a loop; `None` for a one-shot or a sound with none.
    pub bpm: Option<f32>,
    pub key: Option<os_dsp::analysis::Key>,
    pub one_shot: bool,
}

/// Where a file's detection stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Working,
    Done(Found),
}

type Stamp = (PathBuf, u64, u64);

fn map() -> &'static Mutex<HashMap<Stamp, State>> {
    static M: OnceLock<Mutex<HashMap<Stamp, State>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(load_cache().into_iter().map(|(k, v)| (k, State::Done(v))).collect()))
}

/// Bumped whenever a result arrives: the interface paints again when it changes.
static VERSION: AtomicU64 = AtomicU64::new(0);

/// Tells the interface to paint again (a background result is ready).
pub fn notify() {
    VERSION.fetch_add(1, Ordering::AcqRel);
}

pub fn version() -> u64 {
    VERSION.load(Ordering::Acquire)
}

/// Whether a result arrived since the last call (the interface paints the badges again).
pub fn changed() -> bool {
    static SEEN: AtomicU64 = AtomicU64::new(0);
    SEEN.swap(version(), Ordering::AcqRel) != version()
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    let secs = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    Some((path.to_path_buf(), m.len(), secs))
}

/// The detection for the audio file at `path`: its result when there is one, else it is started and `Working` is
/// returned (ask again after `version` changes). `None` when the file cannot be read.
pub fn get(path: &Path) -> Option<State> {
    let st = stamp(path)?;
    {
        let mut m = map().lock().ok()?;
        if let Some(s) = m.get(&st) {
            return Some(*s);
        }
        m.insert(st.clone(), State::Working);
    }
    let spawned = std::thread::Builder::new().name("browser-detect".into()).spawn({
        let st = st.clone();
        move || {
            let found = detect(&st.0);
            if let Ok(mut m) = map().lock() {
                m.insert(st.clone(), State::Done(found));
                save_cache(&m);
            }
            VERSION.fetch_add(1, Ordering::AcqRel);
        }
    });
    if spawned.is_err()
        && let Ok(mut m) = map().lock()
    {
        m.insert(st, State::Done(Found { bpm: None, key: None, one_shot: false }));
    }
    Some(State::Working)
}

/// Finds the tempo and key of the file (on the calling thread).
pub fn detect(path: &Path) -> Found {
    let none = Found { bpm: None, key: None, one_shot: false };
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("eaudio"))
        && let Ok(m) = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| os_engine::eaudio::meta(&b))
        && (m.bpm.is_some() || m.key.is_some())
    {
        let one_shot = (m.frames as f64) < ONE_SHOT_SECS * f64::from(m.rate.max(1));
        return Found { bpm: m.bpm.filter(|_| !one_shot), key: m.key, one_shot };
    }
    let Ok(s) = os_engine::sample::load(path) else { return none };
    let one_shot = (s.frames() as f64) < ONE_SHOT_SECS * f64::from(s.rate.max(1));
    let found = if one_shot {
        Found { bpm: None, key: os_dsp::analysis::key(&s.left, &s.right, s.rate), one_shot }
    } else {
        let a = os_dsp::analysis::analyze(&s.left, &s.right, s.rate);
        Found { bpm: a.bpm, key: a.key, one_shot }
    };
    // A file in the `.eaudio` library keeps its result in its header for the next time.
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("eaudio")) {
        let _ = os_engine::eaudio::annotate(path);
    }
    found
}

/// The badge texts: "128 BPM" or "One-Shot", and the key ("F# Minor"), when each is known.
pub fn badges(f: &Found) -> Vec<String> {
    let mut v = Vec::new();
    if f.one_shot {
        v.push("One-Shot".to_string());
    } else if let Some(b) = f.bpm {
        v.push(format!("{} BPM", b.round() as i64));
    }
    if let Some(k) = f.key {
        v.push(k.name());
    }
    v
}

fn cache_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    os_paths::user_file(CACHE_FILE)
}

/// One line per file: `length  seconds  bpm|-  root minor|major|-  one-shot(0/1)  path` (tab separated).
fn load_cache() -> Vec<(Stamp, Found)> {
    let Some(text) = cache_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return Vec::new() };
    text.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<(Stamp, Found)> {
    let mut f = line.splitn(6, '\t');
    let len: u64 = f.next()?.parse().ok()?;
    let secs: u64 = f.next()?.parse().ok()?;
    let bpm = match f.next()? {
        "-" => None,
        b => Some(b.parse::<f32>().ok().filter(|b| b.is_finite())?),
    };
    let key = match f.next()? {
        "-" => None,
        k => {
            let (r, m) = k.split_once(' ')?;
            Some(os_dsp::analysis::Key { root: r.parse::<u8>().ok().filter(|&r| r < 12)?, minor: m == "minor" })
        }
    };
    let one_shot = f.next()? == "1";
    let path = PathBuf::from(f.next()?);
    Some(((path, len, secs), Found { bpm, key, one_shot }))
}

fn format_line((path, len, secs): &Stamp, f: &Found) -> String {
    let key = f.key.map_or("-".to_string(), |k| format!("{} {}", k.root % 12, if k.minor { "minor" } else { "major" }));
    format!("{len}\t{secs}\t{}\t{key}\t{}\t{}", f.bpm.map_or("-".to_string(), |b| b.to_string()), u8::from(f.one_shot), path.display())
}

fn save_cache(m: &HashMap<Stamp, State>) {
    let Some(p) = cache_path() else { return };
    let mut lines: Vec<String> = m.iter().filter_map(|(k, s)| if let State::Done(f) = s { Some(format_line(k, f)) } else { None }).collect();
    lines.sort();
    lines.truncate(CACHE_MAX);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("part");
    if std::fs::write(&tmp, lines.join("\n") + "\n").is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_lines_round_trip_and_bad_ones_are_dropped() {
        let st: Stamp = (PathBuf::from("/a b/loop.wav"), 1234, 99);
        let f = Found { bpm: Some(128.0), key: Some(os_dsp::analysis::Key { root: 6, minor: true }), one_shot: false };
        assert_eq!(parse_line(&format_line(&st, &f)), Some((st.clone(), f)));
        let one = Found { bpm: None, key: None, one_shot: true };
        assert_eq!(parse_line(&format_line(&st, &one)), Some((st, one)));
        for bad in ["", "x\ty", "1\t2\tnan\t-\t0\tp", "1\t2\t-\t99 minor\t0\tp", "1\t2\t-\t-\t0"] {
            assert_eq!(parse_line(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn badges_read_clearly() {
        let key = Some(os_dsp::analysis::Key { root: 6, minor: true });
        assert_eq!(badges(&Found { bpm: Some(127.6), key, one_shot: false }), ["128 BPM", "F# Minor"]);
        assert_eq!(badges(&Found { bpm: None, key: None, one_shot: true }), ["One-Shot"]);
        assert!(badges(&Found { bpm: None, key: None, one_shot: false }).is_empty());
    }

    /// A short tone is a one-shot with a key, a long beat pattern has a tempo, a file seen again is answered from memory,
    /// and an `.eaudio` header is read instead of decoding the audio.
    #[test]
    fn detection_finds_one_shots_loops_and_reads_eaudio_headers() {
        let dir = std::env::temp_dir().join(format!("eros-detect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rate = 44100usize;
        let write = |name: &str, secs: f32, f: &dyn Fn(usize) -> f32| {
            let n = (secs * rate as f32) as usize;
            let pcm: Vec<f32> = (0..n).flat_map(|i| [f(i), f(i)]).collect();
            let p = dir.join(name);
            os_engine::wav::write_f32_stereo(&mut std::fs::File::create(&p).unwrap(), rate as u32, &pcm).unwrap();
            p
        };
        let a3 = |i: usize| 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / rate as f32).sin();
        let shot = write("a3.wav", 0.8, &a3);
        let f = detect(&shot);
        assert!(f.one_shot && f.bpm.is_none(), "{f:?}");
        assert_eq!(f.key.map(|k| k.root), Some(9), "an A tone is in A: {f:?}");
        // 120 BPM: a click every half second over 8 seconds.
        let beats = write("beats.wav", 8.0, &|i| if (i % (rate / 2)) < 400 { 0.9 * (i as f32 * 0.3).sin() } else { 0.0 });
        let f = detect(&beats);
        assert!(!f.one_shot && f.bpm.is_some_and(|b| (b - 120.0).abs() < 4.0 || (b - 60.0).abs() < 2.0), "{f:?}");
        let lib = dir.join("lib");
        let copy = os_engine::eaudio::compile(&beats, &lib).unwrap();
        assert_eq!(detect(&copy), Found { one_shot: false, ..f });
        // The same file asked for twice: the first starts the work, the answer then comes from memory.
        assert!(matches!(get(&shot), Some(State::Working | State::Done(_))));
        let t0 = std::time::Instant::now();
        let done = loop {
            if let Some(State::Done(d)) = get(&shot) {
                break d;
            }
            assert!(t0.elapsed().as_secs() < 30, "the detection did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(done.one_shot);
        assert_eq!(get(&dir.join("missing.wav")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
