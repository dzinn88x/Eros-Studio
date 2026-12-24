// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! `.eaudio`, Eros Studio's own sample file (EROS_SAMPLER).
//!
//! A sample compiled once from any audio file: a small header with the name, the rate, the channels, the frames, the
//! root note (only when something knows it: never a made-up default, a sample keeps whatever pitch it has), the tempo
//! (BPM) and the key found by `os_dsp::analysis` when the file is compiled, then the audio.
//!
//! The audio is **spectrally compressed** by default (codec `mdct1`, `crate::spectral`): an MDCT, one flat quantiser step
//! (`2^-13`, noise about -89 dBFS) and a Rice code, so a file is much smaller than the sound it holds and what comes
//! out differs from the source by that noise. `Codec::Raw` (`f32le`) keeps the decoded source exactly: 32-bit floats,
//! little-endian, left and right interleaved. A file says which it is in its header (`codec=`).
//! (The prompt's sinusoidal + noise model was not built: it is a project of its own.)
//!
//! ```text
//! "EAUD"  version u8 (1)  header_len u32 LE  header (UTF-8 lines `key=value`)  audio (by `codec`)
//! ```

use crate::sample::{Sample, SampleError};
use std::path::{Path, PathBuf};

/// The file's first four bytes.
pub const MAGIC: &[u8; 4] = b"EAUD";
/// The only version written, and the newest read.
pub const VERSION: u8 = 1;
const MAX_HEADER: usize = 16 * 1024;

/// What the header says.
#[derive(Debug, Clone, PartialEq)]
pub struct Meta {
    /// The source file's name without its extension.
    pub name: String,
    pub rate: u32,
    pub frames: usize,
    /// The MIDI note the sample sounds at, when known; `None` leaves it to the sampler's own Root note setting.
    pub root_note: Option<u8>,
    /// The BPM of a loop, when known.
    pub bpm: Option<f32>,
    /// The key found in the sound (tonic and mode), when it has a pitched content.
    pub key: Option<os_dsp::analysis::Key>,
}

impl Meta {
    pub fn new(name: &str, rate: u32, frames: usize) -> Meta {
        Meta { name: name.to_string(), rate, frames, root_note: None, bpm: None, key: None }
    }
}

/// Whether `bytes` start as an `.eaudio` file.
pub fn is_eaudio(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

fn header_text(meta: &Meta, rate: u32, frames: usize, codec: Codec) -> String {
    let name: String = meta.name.chars().filter(|c| !c.is_control()).collect();
    let mut header = format!("name={name}\nrate={rate}\nchannels=2\nframes={frames}\n");
    match codec {
        Codec::Raw => header.push_str("codec=f32le\n"),
        Codec::Spectral { step_exp } => header.push_str(&format!("codec=mdct1\nstep={step_exp}\n")),
    }
    if let Some(n) = meta.root_note {
        header.push_str(&format!("root={n}\n"));
    }
    if let Some(b) = meta.bpm {
        header.push_str(&format!("bpm={b}\n"));
    }
    if let Some(k) = meta.key {
        header.push_str(&format!("key={} {}\n", k.root % 12, if k.minor { "minor" } else { "major" }));
    }
    header
}

/// How the audio is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// 32-bit floats, exactly as decoded.
    Raw,
    /// Spectral compression with a step of `2^-step_exp` (`crate::spectral`).
    Spectral { step_exp: u8 },
}

impl Default for Codec {
    fn default() -> Codec {
        Codec::Spectral { step_exp: 13 }
    }
}

/// `s` as an `.eaudio` file with `meta` (its rate and frames are taken from `s`), spectrally compressed.
pub fn encode(s: &Sample, meta: &Meta) -> Result<Vec<u8>, String> {
    encode_with(s, meta, Codec::default())
}

/// `encode`, with the audio stored as `codec` says.
pub fn encode_with(s: &Sample, meta: &Meta, codec: Codec) -> Result<Vec<u8>, String> {
    if s.frames() == 0 {
        return Err("the sample is empty".into());
    }
    let header = header_text(meta, s.rate, s.frames(), codec);
    let audio = match codec {
        Codec::Raw => {
            let mut a = Vec::with_capacity(s.frames() * 8);
            for (l, r) in s.left.iter().zip(&s.right) {
                a.extend_from_slice(&l.to_le_bytes());
                a.extend_from_slice(&r.to_le_bytes());
            }
            a
        }
        Codec::Spectral { step_exp } => crate::spectral::encode(&s.left, &s.right, step_exp),
    };
    let mut out = Vec::with_capacity(9 + header.len() + audio.len());
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&(header.len() as u32).to_le_bytes());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&audio);
    Ok(out)
}

/// An `.eaudio` file written as the sound comes in, spectrally compressed: the audio goes to `<file>.body` as it is
/// coded, and `finish` puts the header (which names the frames, so it can only be written at the end) in front. Only
/// a few blocks of the sound are in memory, whatever the length.
pub struct Writer {
    file: PathBuf,
    body: PathBuf,
    out: Option<std::io::BufWriter<std::fs::File>>,
    enc: crate::spectral::Encoder,
    meta: Meta,
    step_exp: u8,
}

impl Writer {
    pub fn create(file: &Path, meta: Meta) -> std::io::Result<Writer> {
        let mut body = file.as_os_str().to_owned();
        body.push(".body");
        let body = PathBuf::from(body);
        let step_exp = 13;
        Ok(Writer {
            file: file.to_path_buf(),
            out: Some(std::io::BufWriter::new(std::fs::File::create(&body)?)),
            body,
            enc: crate::spectral::Encoder::new(step_exp),
            meta,
            step_exp,
        })
    }

    pub fn push(&mut self, left: &[f32], right: &[f32]) -> std::io::Result<()> {
        use std::io::Write;
        self.enc.push(left, right);
        let bytes = self.enc.take();
        self.out.as_mut().map_or(Ok(()), |o| o.write_all(&bytes))
    }

    /// Frames pushed so far.
    pub fn frames(&self) -> usize {
        self.enc.frames()
    }

    /// The file is complete; returns its frames. An empty take makes no file.
    pub fn finish(mut self) -> std::io::Result<u64> {
        use std::io::Write;
        let frames = self.enc.frames();
        let rest = std::mem::replace(&mut self.enc, crate::spectral::Encoder::new(self.step_exp)).finish();
        let mut out = self.out.take().ok_or_else(|| std::io::Error::other("finished"))?;
        out.write_all(&rest)?;
        out.flush()?;
        drop(out);
        if frames == 0 {
            let _ = std::fs::remove_file(&self.body);
            return Err(std::io::Error::other("the take is empty"));
        }
        let header = header_text(&self.meta, self.meta.rate, frames, Codec::Spectral { step_exp: self.step_exp });
        let mut f = std::io::BufWriter::new(std::fs::File::create(&self.file)?);
        f.write_all(MAGIC)?;
        f.write_all(&[VERSION])?;
        f.write_all(&(header.len() as u32).to_le_bytes())?;
        f.write_all(header.as_bytes())?;
        std::io::copy(&mut std::fs::File::open(&self.body)?, &mut f)?;
        f.flush()?;
        std::fs::remove_file(&self.body)?;
        Ok(frames as u64)
    }
}

/// The header of an `.eaudio` file and where its audio starts.
fn header(bytes: &[u8]) -> Result<(Meta, usize, Codec), String> {
    if !is_eaudio(bytes) {
        return Err("not an .eaudio file".into());
    }
    match bytes.get(4) {
        Some(&v) if v <= VERSION && v > 0 => {}
        Some(_) => return Err("this .eaudio file is from a newer Eros Studio".into()),
        None => return Err("the .eaudio file is cut short".into()),
    }
    let len = u32::from_le_bytes(bytes.get(5..9).ok_or("the .eaudio file is cut short")?.try_into().map_err(|_| "cut short")?) as usize;
    if len > MAX_HEADER {
        return Err("the .eaudio header is too large".into());
    }
    let text = std::str::from_utf8(bytes.get(9..9 + len).ok_or("the .eaudio file is cut short")?).map_err(|_| "the .eaudio header is not text")?;
    let mut m = Meta { name: String::new(), rate: 0, frames: 0, root_note: None, bpm: None, key: None };
    let (mut codec, mut step) = ("f32le", 13u8);
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            "name" => m.name = v.to_string(),
            "rate" => m.rate = v.parse().map_err(|_| "rate is not a number")?,
            "frames" => m.frames = v.parse().map_err(|_| "frames is not a number")?,
            "root" => m.root_note = Some(v.parse::<u8>().ok().filter(|&n| n < 128).ok_or("root is not a note")?),
            "codec" => match v {
                "f32le" | "mdct1" => codec = if v == "mdct1" { "mdct1" } else { "f32le" },
                _ => return Err(format!("the .eaudio codec {v:?} is not known to this build")),
            },
            "step" => step = v.parse::<u8>().ok().filter(|&n| (1..=30).contains(&n)).ok_or("step is not a number from 1 to 30")?,
            "key" => {
                m.key = v.split_once(' ').and_then(|(r, mode)| {
                    let root = r.parse::<u8>().ok().filter(|&r| r < 12)?;
                    Some(os_dsp::analysis::Key { root, minor: match mode { "minor" => true, "major" => false, _ => return None } })
                })
            }
            "bpm" => m.bpm = v.parse().ok().filter(|b: &f32| b.is_finite() && *b > 0.0),
            _ => {}
        }
    }
    if m.rate == 0 || m.frames == 0 {
        return Err("the .eaudio header has no rate or length".into());
    }
    let codec = if codec == "mdct1" { Codec::Spectral { step_exp: step } } else { Codec::Raw };
    Ok((m, 9 + len, codec))
}

/// The header of the `.eaudio` file in `bytes`, without decoding the audio.
pub fn meta(bytes: &[u8]) -> Result<Meta, String> {
    header(bytes).map(|h| h.0)
}

/// The sample and the header of the `.eaudio` file in `bytes`.
pub fn decode(bytes: &[u8]) -> Result<(Sample, Meta), String> {
    let (m, at, codec) = header(bytes)?;
    let data = &bytes[at..];
    let (left, right) = match codec {
        Codec::Raw => {
            if m.frames.checked_mul(8) != Some(data.len()) {
                return Err(format!("the audio holds {} bytes, the header names {} frames", data.len(), m.frames));
            }
            let (mut left, mut right) = (Vec::with_capacity(m.frames), Vec::with_capacity(m.frames));
            for f in data.chunks_exact(8) {
                left.push(f32::from_le_bytes([f[0], f[1], f[2], f[3]]));
                right.push(f32::from_le_bytes([f[4], f[5], f[6], f[7]]));
            }
            (left, right)
        }
        Codec::Spectral { step_exp } => crate::spectral::decode(data, m.frames, step_exp)?,
    };
    Ok((Sample { rate: m.rate, left, right }, m))
}

/// The `.eaudio` bytes of the audio file at `path` (no tempo or key search: only for keeping the audio inside a project),
/// made once per file and kept while the file is unchanged.
pub fn embed_bytes(path: &Path) -> Result<std::sync::Arc<Vec<u8>>, String> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    type Memo = Mutex<HashMap<PathBuf, ((u64, Option<std::time::SystemTime>), Arc<Vec<u8>>)>>;
    static MEMO: OnceLock<Memo> = OnceLock::new();
    let memo = MEMO.get_or_init(Default::default);
    let stamp = std::fs::metadata(path).map(|m| (m.len(), m.modified().ok())).map_err(|e| e.to_string())?;
    if let Some(b) = memo.lock().ok().and_then(|m| m.get(path).filter(|(s, _)| *s == stamp).map(|(_, b)| b.clone())) {
        return Ok(b);
    }
    let s = crate::sample::load(path).map_err(|e| e.to_string())?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let bytes = Arc::new(encode(&s, &Meta::new(&stem, s.rate, s.frames()))?);
    if let Ok(mut m) = memo.lock() {
        m.insert(path.to_owned(), (stamp, bytes.clone()));
    }
    Ok(bytes)
}

/// Writes the `.eaudio` file `bytes` into `dir` under a name made from its content (the same bytes, the same file),
/// unless it is there; its path. The bytes must be a readable `.eaudio` file.
pub fn extract(bytes: &[u8], dir: &Path) -> Result<PathBuf, String> {
    meta(bytes)?;
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let dest = dir.join(format!("{hash:016x}.eaudio"));
    if dest.metadata().is_ok_and(|m| m.len() == bytes.len() as u64) {
        return Ok(dest);
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{hash:016x}.part"));
    std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &dest)).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// Where `src`'s compiled copy lies in `dir`: its name, a hash of its full path (two `kick.wav` in different folders
/// are two files) and `.eaudio`.
pub fn compiled_path(src: &Path, dir: &Path) -> PathBuf {
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "sample".into());
    let full = std::path::absolute(src).unwrap_or_else(|_| src.to_owned());
    let hash = full.to_string_lossy().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    dir.join(format!("{stem}-{:08x}.eaudio", hash as u32))
}

/// Compiles the audio file `src` into `dir` (`compiled_path`; kept when it is there already and not older than `src`),
/// with no root note and the tempo and key found; the new file's path. A `.eaudio` source is returned as it is.
pub fn compile(src: &Path, dir: &Path) -> Result<PathBuf, SampleError> {
    compile_with(src, dir, true)
}

/// `compile`; `analyse` = search the tempo and the key (a second or so for a long sound: `annotate` does it later).
pub fn compile_with(src: &Path, dir: &Path, analyse: bool) -> Result<PathBuf, SampleError> {
    let err = |message: String| SampleError::Decode { path: src.to_owned(), message };
    if src.extension().is_some_and(|e| e.eq_ignore_ascii_case("eaudio")) {
        return Ok(src.to_owned());
    }
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "sample".into());
    let dest = compiled_path(src, dir);
    let newer = |a: &Path, b: &Path| a.metadata().and_then(|m| m.modified()).ok().zip(b.metadata().and_then(|m| m.modified()).ok()).is_some_and(|(a, b)| a >= b);
    if dest.is_file() && newer(&dest, src) {
        return Ok(dest);
    }
    let s = crate::sample::load(src)?;
    // The tempo and the key go into the header (`os_dsp::analysis`): found once and kept with the audio.
    let found = if analyse { os_dsp::analysis::analyze(&s.left, &s.right, s.rate) } else { os_dsp::analysis::Analysis { bpm: None, key: None } };
    let meta = Meta { bpm: found.bpm, key: found.key, ..Meta::new(&stem, s.rate, s.frames()) };
    let bytes = encode(&s, &meta).map_err(err)?;
    write_whole(&dest, &bytes).map_err(|source| SampleError::Io { path: dest.clone(), source })?;
    Ok(dest)
}

/// Written whole under another name first: a half-written file is never read.
fn write_whole(dest: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = dest.with_extension("eaudio.part");
    std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, dest))
}

/// Finds the tempo and the key of the `.eaudio` file at `file` when its header has none, and writes them into the
/// header; the audio bytes are kept as they are (nothing is encoded twice). `Ok(false)` when the header had them.
pub fn annotate(file: &Path) -> Result<bool, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let (m, at, codec) = header(&bytes)?;
    if m.bpm.is_some() || m.key.is_some() {
        return Ok(false);
    }
    let (s, _) = decode(&bytes)?;
    let found = os_dsp::analysis::analyze(&s.left, &s.right, s.rate);
    if found.bpm.is_none() && found.key.is_none() {
        return Ok(false);
    }
    let m = Meta { bpm: found.bpm, key: found.key, ..m };
    let head = header_text(&m, m.rate, m.frames, codec);
    let mut out = Vec::with_capacity(9 + head.len() + bytes.len() - at);
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&(head.len() as u32).to_le_bytes());
    out.extend_from_slice(head.as_bytes());
    out.extend_from_slice(&bytes[at..]);
    write_whole(file, &out).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize) -> Sample {
        let l: Vec<f32> = (0..frames).map(|i| ((i as f32) * 0.05).sin() * 0.7).collect();
        let r: Vec<f32> = (0..frames).map(|i| ((i as f32) * 0.031).cos() * 0.4).collect();
        Sample { rate: 44100, left: l, right: r }
    }

    #[test]
    fn a_streamed_file_reads_back_like_the_whole_one() {
        let dir = std::env::temp_dir().join(format!("eros-writer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = tone(30_000);
        let file = dir.join("take.eaudio");
        let mut w = Writer::create(&file, Meta::new("take", 44100, 0)).unwrap();
        for (a, b) in s.left.chunks(777).zip(s.right.chunks(777)) {
            w.push(a, b).unwrap();
        }
        assert_eq!(w.finish().unwrap(), 30_000);
        assert!(!dir.join("take.eaudio.body").exists());
        let bytes = std::fs::read(&file).unwrap();
        let (back, m) = decode(&bytes).unwrap();
        assert_eq!((m.frames, m.rate, back.frames()), (30_000, 44100, 30_000));
        let whole = decode(&encode(&s, &Meta::new("take", 44100, 0)).unwrap()).unwrap().0;
        assert_eq!(back.left, whole.left);
        let empty = Writer::create(&dir.join("e.eaudio"), Meta::new("e", 44100, 0)).unwrap();
        assert!(empty.finish().is_err() && !dir.join("e.eaudio").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn round_trip_is_exact_and_keeps_the_header() {
        let s = tone(10_000);
        let mut m = Meta::new("Piano_Chord_Cm", 44100, s.frames());
        m.bpm = Some(128.0);
        m.key = Some(os_dsp::analysis::Key { root: 6, minor: true });
        let with_root = Meta { root_note: Some(57), ..m.clone() };
        assert_eq!(meta(&encode(&s, &with_root).unwrap()).unwrap().root_note, Some(57));
        let bytes = encode_with(&s, &m, Codec::Raw).unwrap();
        assert!(is_eaudio(&bytes) && bytes.len() > s.frames() * 8);
        let (back, bm) = decode(&bytes).unwrap();
        assert_eq!(bm, m);
        assert_eq!(bm.root_note, None, "no root is invented");
        assert_eq!((back.rate, back.frames()), (44100, 10_000));
        assert_eq!(back.left, s.left);
        assert_eq!(back.right, s.right);
        assert_eq!(meta(&bytes).unwrap().name, "Piano_Chord_Cm");
    }

    /// The default coding: smaller than the raw file, the sound within the noise of the step, the header kept.
    #[test]
    fn spectral_is_the_default_and_smaller() {
        let s = tone(200_000);
        let mut m = Meta::new("Loop", 44100, s.frames());
        m.bpm = Some(100.0);
        let (spectral, raw) = (encode(&s, &m).unwrap(), encode_with(&s, &m, Codec::Raw).unwrap());
        assert!(spectral.len() * 3 < raw.len(), "{} against {}", spectral.len(), raw.len());
        let (back, bm) = decode(&spectral).unwrap();
        assert_eq!((bm.bpm, bm.name.as_str(), back.frames()), (Some(100.0), "Loop", 200_000));
        let n = (2 * s.frames()) as f64;
        let sq: f64 = s.left.iter().zip(&back.left).chain(s.right.iter().zip(&back.right)).map(|(a, b)| f64::from(a - b).powi(2)).sum();
        let rms = (sq / n).sqrt();
        assert!(rms < 6.0e-5 && rms > 0.0, "noise {rms} rms (-{} dBFS)", -20.0 * rms.log10());
    }

    #[test]
    fn bad_files_are_refused_not_panicked_on() {
        let good = encode(&tone(2000), &Meta::new("x", 44100, 2000)).unwrap();
        assert!(decode(b"RIFFxxxx").is_err() && decode(b"EAUD").is_err() && decode(b"").is_err());
        let mut newer = good.clone();
        newer[4] = 9;
        assert!(decode(&newer).unwrap_err().contains("newer"));
        assert!(decode(&good[..good.len() / 2]).is_err());
        let mut codec = good.clone();
        let at = codec.windows(5).position(|w| w == b"mdct1").unwrap();
        codec[at..at + 5].copy_from_slice(b"flacx");
        assert!(decode(&codec).unwrap_err().contains("codec"));
        let mut huge = good.clone();
        huge[5..9].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&huge).is_err());
        for cut in 0..20 {
            let _ = decode(&good[..cut]);
        }
        assert!(encode(&Sample { rate: 44100, left: vec![], right: vec![] }, &Meta::new("x", 44100, 0)).is_err());
    }

    /// A WAV compiles to `<name>.eaudio` with no root note, loads through `sample::load`, and a second compile keeps the file.
    #[test]
    fn compile_a_wav_and_load_it_back() {
        let dir = std::env::temp_dir().join(format!("eros-eaudio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = tone(5000);
        let wav = dir.join("Piano_Chord_Cm.wav");
        let pcm: Vec<f32> = s.left.iter().zip(&s.right).flat_map(|(&l, &r)| [l, r]).collect();
        crate::wav::write_f32_stereo(&mut std::fs::File::create(&wav).unwrap(), 44100, &pcm).unwrap();
        let out = compile(&wav, &dir.join("lib")).unwrap();
        assert!(out.file_name().unwrap().to_string_lossy().starts_with("Piano_Chord_Cm-"));
        assert_ne!(out, compiled_path(&dir.join("other").join("Piano_Chord_Cm.wav"), &dir.join("lib")), "the same name in another folder is another file");
        let m = meta(&std::fs::read(&out).unwrap()).unwrap();
        assert_eq!((m.root_note, m.name.as_str(), m.frames), (None, "Piano_Chord_Cm", 5000));
        assert!(m.bpm.is_some_and(|b| (60.0..=180.0).contains(&b)), "the tempo is in the header: {:?}", m.bpm);
        // The file's audio is a pure 440 Hz-ish tone made of two sines: a key is found (or none), never a wrong shape.
        assert!(m.key.is_none_or(|k| k.root < 12));
        let loaded = crate::sample::load(&out).unwrap();
        assert_eq!(loaded.frames(), 5000);
        // Compiled without a search, then annotated: the audio bytes stay as they were.
        let quick = compile_with(&dir.join("quick.wav").with_file_name("Piano_Chord_Cm.wav"), &dir.join("lib2"), false).unwrap();
        assert_eq!(meta(&std::fs::read(&quick).unwrap()).unwrap().bpm, None);
        let before = std::fs::read(&quick).unwrap();
        let at = header(&before).unwrap().1;
        let _ = annotate(&quick).unwrap();
        let after = std::fs::read(&quick).unwrap();
        assert_eq!(&before[at..], &after[header(&after).unwrap().1..]);
        assert_eq!(decode(&before).unwrap().0, decode(&after).unwrap().0);
        let stamp = out.metadata().unwrap().modified().unwrap();
        assert_eq!(compile(&wav, &dir.join("lib")).unwrap(), out);
        assert_eq!(out.metadata().unwrap().modified().unwrap(), stamp, "left as it was");
        assert_eq!(compile(&out, &dir).unwrap(), out);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
