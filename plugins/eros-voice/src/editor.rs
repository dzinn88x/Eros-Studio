// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Voice's editor, in two tabs.
//!
//! **Timbre**: the voice's knobs (formant size, breath, growl, brightness, openness, vibrato free or tied to the tempo, glide), the host's
//! offsets, the harmony, the voice file browser (a recording becomes a voice; `.evoice` loads and saves) and the lyric (a `.txt`
//! file). **Sample**: a grid of note blocks with the syllable inside (drag = start and pitch, the right edge = length, double-click on an
//! empty spot adds a note, right-click deletes), the harmony's ghost notes, the scale with "Snap", and the flow generator.
//! There is no keyboard input in the editor window, so lyrics come from `.txt` files and are spread over the notes with "Lyric -> notes".

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};

use nice_plug::context::gui::GuiContext;
use os_dsp::rack::Scale;
use os_dsp::voice::{Profile, FIELDS};
use os_dsp::voice_score::{Score, ScoreNote, FLOWS};
use os_panel::app::{App, AppEditor, Event};
use os_panel::{dragged, Hit, Logic};
use os_theme::Color;
use os_ui::{Canvas, Font, Rect};

use crate::{Harmony, Shared, VoiceParams};

pub const W: u32 = 880;
pub const H: u32 = 540;

const BG: Color = Color::rgb(0x16181c);
const PANEL: Color = Color::rgb(0x20242a);
const CARD: Color = Color::rgb(0x282d35);
const EDGE: Color = Color::rgb(0x3a4049);
const TEXT: Color = Color::rgb(0xd9dde3);
const DIM: Color = Color::rgb(0x8b929d);
const FAINT: Color = Color::rgb(0x5d636d);
const TRACK: Color = Color::rgb(0x12141a);
const ACCENT: Color = Color::rgb(0x7a8cf0);
const NOTE: Color = Color::rgb(0x5568d8);
const NOTE_SEL: Color = Color::rgb(0x8c9bff);
const GHOST: Color = Color::rgb(0x34397a);

const GX: f32 = 14.0;
const GY: f32 = 98.0;
const GW: f32 = 852.0;
const GH: f32 = 396.0;
const LO: i32 = 48;
const HI: i32 = 83;
const ROW: f32 = 22.0;
const KNOB: f32 = 46.0;
const GRID: f32 = 0.25;

const GRID_BARS: [u32; 5] = [1, 2, 4, 8, 16];
const VIB_DIVS: [f32; 4] = [0.0, 1.0, 2.0, 4.0];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Tab(bool),
    Param(&'static str),
    /// A knob of the voice (index into `FIELDS`).
    Knob(usize),
    VibSync,
    Files,
    LyricFile,
    SaveVoice,
    Entry(usize),
    Up,
    Close,
    Grid,
    Scale,
    Root,
    Snap,
    Bars,
    Flow,
    Seed,
    Generate,
    Clear,
    Spread,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    Knob { idx: usize, y0: f32, n0: f32 },
    /// Moving a note: where inside it (beats, semitones) it was grabbed.
    Move { idx: usize, dx: f32, dp: i32 },
    Resize { idx: usize },
}

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    Voice,
    Lyric,
}

struct Browser {
    dir: PathBuf,
    entries: Vec<(String, bool)>,
    scroll: f32,
    purpose: Purpose,
}

fn list_dir(dir: &Path, purpose: Purpose) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let is_dir = e.path().is_dir();
            let ext = e.path().extension().and_then(|x| x.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
            let keep = match purpose {
                Purpose::Voice => ["wav", "flac", "ogg", "mp3", "aif", "aiff", "evoice"].contains(&ext.as_str()),
                Purpose::Lyric => ext == "txt" || ext == "lrc",
            };
            (is_dir || keep).then_some((name, is_dir))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    v
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Where voices are saved.
pub fn voices_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".local/share"))).unwrap_or_else(|| PathBuf::from("."));
    base.join("eros-studio").join("voices")
}

fn last_dir() -> &'static Mutex<Option<PathBuf>> {
    static D: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(None))
}

fn note_name(key: i32) -> String {
    const N: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", N[key.rem_euclid(12) as usize], key.div_euclid(12) - 1)
}

fn to_norm(i: usize, v: f32) -> f32 {
    ((v - FIELDS[i].min) / (FIELDS[i].max - FIELDS[i].min)).clamp(0.0, 1.0)
}

fn from_norm(i: usize, n: f32) -> f32 {
    FIELDS[i].min + (FIELDS[i].max - FIELDS[i].min) * n.clamp(0.0, 1.0)
}

fn value_text(i: usize, v: f32) -> String {
    match i {
        0 => format!("{v:+.1} st"),
        5 => format!("{v:.1} Hz"),
        6 => format!("{v:.0} ct"),
        7 => format!("{:.0} ms", v * 1000.0),
        8 => format!("{v:.2}x"),
        _ => format!("{:.0} %", v * 100.0),
    }
}

/// A recording being turned into a voice.
struct Job {
    name: String,
    rx: Receiver<Result<Profile, String>>,
}

pub struct VoiceUi {
    _params: Arc<VoiceParams>,
    shared: Arc<Shared>,
    logic: Logic,
    sample_tab: bool,
    profile: Profile,
    score: Score,
    sel: Option<usize>,
    hits: Vec<(Rect, Act)>,
    drag: Drag,
    hover: Option<Act>,
    browser: Option<Browser>,
    job: Option<Job>,
    flow: usize,
    seed: u32,
    note: String,
    out_dir: Option<PathBuf>,
}

impl VoiceUi {
    pub fn new(params: Arc<VoiceParams>, shared: Arc<Shared>, ctx: Option<GuiContext>) -> VoiceUi {
        let logic = Logic::new(&*params, ctx);
        VoiceUi {
            profile: shared.profile(),
            score: shared.score(),
            _params: params,
            shared,
            logic,
            sample_tab: false,
            sel: None,
            hits: Vec::new(),
            drag: Drag::None,
            hover: None,
            browser: None,
            job: None,
            flow: 0,
            seed: 1,
            note: String::new(),
            out_dir: None,
        }
    }

    fn at(&self, x: f32, y: f32) -> Option<Act> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    fn edit_voice(&mut self, f: impl FnOnce(&mut Profile)) {
        self.shared.edit_profile(f);
        self.profile = self.shared.profile();
    }

    /// Changes the score now (kept sorted on the shared copy).
    fn push_score(&mut self) {
        let local = self.score.clone();
        self.shared.edit_score(|s| *s = local);
    }

    fn edit_notes(&mut self, f: impl FnOnce(&mut Score)) {
        f(&mut self.score);
        self.push_score();
        self.score = self.shared.score();
        self.sel = None;
    }

    // ----- geometry of the grid

    fn row_h() -> f32 {
        GH / (HI - LO + 1) as f32
    }

    fn x_of(&self, beat: f32) -> f32 {
        GX + beat / self.score.beats() * GW
    }

    fn beat_at(&self, x: f32) -> f32 {
        (x - GX) / GW * self.score.beats()
    }

    fn y_of(pitch: i32) -> f32 {
        GY + (HI - pitch) as f32 * Self::row_h()
    }

    fn pitch_at(y: f32) -> i32 {
        (HI - ((y - GY) / Self::row_h()).floor() as i32).clamp(LO, HI)
    }

    fn note_rect(&self, n: &ScoreNote) -> Rect {
        let w = (n.len / self.score.beats() * GW).max(4.0);
        Rect::new(self.x_of(n.start), Self::y_of(n.pitch as i32), w, Self::row_h())
    }

    fn note_at(&self, x: f32, y: f32) -> Option<usize> {
        self.score.notes.iter().rposition(|n| self.note_rect(n).contains(x, y))
    }

    // ----- painting

    fn knob(&mut self, c: &mut Canvas, x: f32, y: f32, label: &str, norm: f32, text: &str, act: Act) {
        let small = Font::new(10);
        let cell = Rect::new(x, y, KNOB + 8.0, 58.0);
        let lit = self.hover == Some(act);
        c.text_center(small, Rect::new(x, y, KNOB + 8.0, 11.0), if lit { TEXT } else { DIM }, label);
        let (cx, cy, r) = (cell.cx(), y + 28.0, 14.0);
        c.fill_circle(cx, cy, r, TRACK);
        let start = 0.75 * std::f32::consts::PI;
        let sweep = 1.5 * std::f32::consts::PI;
        let n = norm.clamp(0.0, 1.0);
        c.arc(cx, cy, r - 1.5, start, sweep, 2.5, EDGE);
        c.arc(cx, cy, r - 1.5, start, sweep * n.max(0.004), 2.5, ACCENT);
        let a = start + sweep * n;
        c.line(cx + a.cos() * 3.0, cy + a.sin() * 3.0, cx + a.cos() * (r - 3.0), cy + a.sin() * (r - 3.0), 1.5, TEXT);
        c.text_center(small, Rect::new(x - 4.0, y + 45.0, KNOB + 16.0, 12.0), DIM, text);
        self.hits.push((cell, act));
    }

    fn param_knob(&mut self, c: &mut Canvas, x: f32, y: f32, label: &str, id: &'static str) {
        if let Some(s) = self.logic.vals.shown(id) {
            let text = s.text.clone();
            self.knob(c, x, y, label, s.norm, &text, Act::Param(id));
        }
    }

    fn chip(&mut self, c: &mut Canvas, r: Rect, text: &str, on: Option<bool>, act: Act) {
        let hot = self.hover == Some(act);
        let fill = if on == Some(true) { ACCENT } else if hot { EDGE } else { CARD };
        c.fill_rrect(r, 4.0, fill);
        c.stroke_rrect(r, 4.0, 1.0, EDGE);
        c.text_center(Font::new(11), r, if on == Some(true) { BG } else { TEXT }, text);
        self.hits.push((r, act));
    }

    fn draw(&mut self, c: &mut Canvas) {
        self.hits.clear();
        if self.drag == Drag::None {
            self.profile = self.shared.profile();
            self.score = self.shared.score();
        }
        c.clear(BG);
        let (big, small, mid) = (Font::new(15), Font::new(10), Font::new(12));
        c.fill_rect(Rect::new(0.0, 0.0, W as f32, 58.0), PANEL);
        c.text(big, 14.0, 15.0, TEXT, "Eros Voice");
        let st = self.sample_tab;
        self.chip(c, Rect::new(120.0, 16.0, 70.0, ROW), "Timbre", Some(!st), Act::Tab(false));
        self.chip(c, Rect::new(196.0, 16.0, 70.0, ROW), "Sample", Some(st), Act::Tab(true));
        c.text_right(small, W as f32 - 90.0, 12.0, FAINT, &format!("{:.0} voices", self.shared.voices()));
        self.param_knob(c, W as f32 - 76.0, 0.0, "Master", "gain");
        if let Some(j) = &self.job {
            c.text_right(small, W as f32 - 90.0, 36.0, ACCENT, &format!("analysing {}...", j.name));
        } else if !self.note.is_empty() {
            let note = self.note.clone();
            c.text_right(small, W as f32 - 90.0, 36.0, DIM, &note);
        }
        if st {
            self.draw_sample(c);
        } else {
            self.draw_timbre(c);
        }
        if self.browser.is_some() {
            self.draw_browser(c);
        }
        self.logic.hits = self
            .hits
            .iter()
            .filter_map(|(r, a)| match a {
                Act::Param(id) => Some(Hit { id, r: *r, stepped: *id == "harmony" }),
                _ => None,
            })
            .collect();
        let _ = mid;
    }

    fn draw_timbre(&mut self, c: &mut Canvas) {
        let (mid, small) = (Font::new(12), Font::new(10));
        c.fill_rrect(Rect::new(8.0, 70.0, W as f32 - 16.0, 460.0), 8.0, PANEL);
        let name = if self.profile.name.is_empty() { "untitled voice".to_string() } else { self.profile.name.clone() };
        c.text_clip(mid, 24.0, 82.0, 300.0, TEXT, &format!("Voice: {name}"));
        self.chip(c, Rect::new(340.0, 78.0, 150.0, ROW), "Recording / voice...", None, Act::Files);
        self.chip(c, Rect::new(496.0, 78.0, 84.0, ROW), "Save voice", None, Act::SaveVoice);
        let step = KNOB + 22.0;
        for i in 0..FIELDS.len() {
            let v = self.profile.v.get(i);
            self.knob(c, 24.0 + step * i as f32, 120.0, FIELDS[i].label, to_norm(i, v), &value_text(i, v), Act::Knob(i));
        }
        let vd = self.profile.v.vib_div;
        let label = if vd > 0.0 { format!("Vibrato: {vd:.0}/beat") } else { "Vibrato: free".to_string() };
        self.chip(c, Rect::new(24.0, 190.0, 150.0, ROW), &label, Some(vd > 0.0), Act::VibSync);
        c.text(small, 24.0, 232.0, FAINT, "Host offsets (automatable, added to the voice)");
        for (j, (id, label)) in [("formant", "Formant"), ("breath", "Breath"), ("growl", "Growl"), ("bright", "Bright")].into_iter().enumerate() {
            self.param_knob(c, 24.0 + step * j as f32, 250.0, label, id);
        }
        c.text(small, 24.0, 330.0, FAINT, "Harmony (a second and third voice at each side)");
        if let Some(s) = self.logic.vals.shown("harmony") {
            let r = Rect::new(24.0, 350.0, 120.0, ROW);
            let text = format!("Harmony: {}", s.text);
            self.chip(c, r, &text, Some(s.norm > 0.0), Act::Param("harmony"));
        }
        self.param_knob(c, 160.0, 340.0, "Level", "hmix");
        c.text(small, 24.0, 420.0, FAINT, "Lyric (each note sings the next syllable; no keyboard here: load a .txt)");
        let lyric = self.shared.lyric();
        let shown = if lyric.trim().is_empty() { "(empty: sings \"la\")".to_string() } else { lyric };
        c.fill_rrect(Rect::new(24.0, 438.0, 600.0, 26.0), 4.0, TRACK);
        c.text_clip(mid, 32.0, 444.0, 584.0, TEXT, &shown);
        self.chip(c, Rect::new(634.0, 439.0, 110.0, ROW), "Lyric file...", None, Act::LyricFile);
        c.text(small, 24.0, 474.0, FAINT, &format!("next syllable: {} of {}", self.shared.next_syllable() + 1, self.shared.syllable_count().max(1)));
    }

    fn draw_sample(&mut self, c: &mut Canvas) {
        let (small, mid) = (Font::new(10), Font::new(11));
        let sc = self.score.clone();
        // controls
        let y = 66.0;
        self.chip(c, Rect::new(14.0, y, 74.0, ROW), &format!("Flow: {}", FLOWS[self.flow]), None, Act::Flow);
        self.chip(c, Rect::new(94.0, y, 66.0, ROW), &format!("Seed {}", self.seed), None, Act::Seed);
        self.chip(c, Rect::new(166.0, y, 72.0, ROW), "Generate", None, Act::Generate);
        self.chip(c, Rect::new(244.0, y, 52.0, ROW), "Clear", None, Act::Clear);
        self.chip(c, Rect::new(302.0, y, 66.0, ROW), &format!("{} bars", sc.bars), None, Act::Bars);
        self.chip(c, Rect::new(374.0, y, 130.0, ROW), &format!("{} {}", note_name(sc.scale_root as i32 + 60).trim_end_matches(char::is_numeric), sc.scale.name()), None, Act::Scale);
        self.chip(c, Rect::new(510.0, y, 40.0, ROW), "Root", None, Act::Root);
        self.chip(c, Rect::new(556.0, y, 54.0, ROW), "Snap", Some(sc.snap), Act::Snap);
        self.chip(c, Rect::new(616.0, y, 100.0, ROW), "Lyric -> notes", None, Act::Spread);
        let grid = Rect::new(GX, GY, GW, GH);
        c.fill_rrect(grid, 4.0, TRACK);
        c.push_clip(grid);
        let rh = Self::row_h();
        for p in LO..=HI {
            let r = Rect::new(GX, Self::y_of(p), GW, rh);
            if sc.in_scale(p as u8) {
                c.fill_rect(r, if p.rem_euclid(12) == sc.scale_root as i32 { Color::rgb(0x1f2433) } else { Color::rgb(0x191c26) });
            }
            if p.rem_euclid(12) == 0 {
                c.text(small, GX + 3.0, r.y - 1.0, FAINT, &note_name(p));
            }
        }
        let beats = sc.beats();
        let mut b = 0.0;
        while b <= beats + 0.001 {
            let x = self.x_of(b);
            let bar = (b / 4.0).fract() == 0.0;
            c.line(x, GY, x, GY + GH, 1.0, if bar { EDGE } else { Color::rgb(0x23262e) });
            b += 1.0;
        }
        let h = self.shared_harmony();
        for (s, l, p) in sc.ghosts(h) {
            let r = Rect::new(self.x_of(s), Self::y_of(p as i32), (l / beats * GW).max(4.0), rh);
            c.fill_rrect(r, 2.0, GHOST);
        }
        for (i, n) in sc.notes.iter().enumerate() {
            if !(LO..=HI).contains(&(n.pitch as i32)) {
                continue;
            }
            let r = self.note_rect(n);
            c.fill_rrect(r, 2.0, if self.sel == Some(i) { NOTE_SEL } else { NOTE });
            c.stroke_rrect(r, 2.0, 1.0, TEXT);
            let t = if n.text.is_empty() { "·" } else { n.text.as_str() };
            c.text_clip(mid, r.x + 3.0, r.y - 1.0, (r.w - 4.0).max(0.0), TEXT, t);
        }
        let beat = self.shared.beat();
        if beat > 0.0 {
            let x = self.x_of(beat % beats);
            c.line(x, GY, x, GY + GH, 1.5, Color::rgb(0xffd060));
        }
        c.pop_clip();
        self.hits.push((grid, Act::Grid));
        c.text(small, GX, GY + GH + 6.0, FAINT, "double-click: add note   drag: move   right edge: length   right-click: delete   wheel: velocity (shift: fine)   plays with the host's transport");
    }

    fn shared_harmony(&self) -> [Option<i32>; 2] {
        self.logic.vals.shown("harmony").map_or([None, None], |s| {
            let all = [Harmony::Off, Harmony::Third, Harmony::Fifth, Harmony::Octave, Harmony::Triad, Harmony::Below];
            let i = (s.norm * (all.len() - 1) as f32).round() as usize;
            all[i.min(all.len() - 1)].intervals()
        })
    }

    fn draw_browser(&mut self, c: &mut Canvas) {
        let area = Rect::new(14.0, 70.0, W as f32 - 28.0, 450.0);
        c.fill_rrect(area, 8.0, PANEL);
        c.stroke_rrect(area, 8.0, 1.0, ACCENT);
        let Some(b) = &self.browser else { return };
        let (dir, entries, scroll, purpose) = (b.dir.to_string_lossy().into_owned(), b.entries.clone(), b.scroll, b.purpose);
        let small = Font::new(11);
        let what = if purpose == Purpose::Voice { "A recording (its voice is taken) or a .evoice" } else { "A lyric (.txt)" };
        c.text_clip(small, area.x + 12.0, area.y + 10.0, area.w - 120.0, TEXT, &format!("{what}:  {dir}"));
        self.chip(c, Rect::new(area.right() - 86.0, area.y + 6.0, 74.0, ROW), "Close", None, Act::Close);
        self.chip(c, Rect::new(area.x + 12.0, area.y + 34.0, 60.0, ROW), "Up ..", None, Act::Up);
        let list = Rect::new(area.x + 12.0, area.y + 64.0, area.w - 24.0, area.h - 76.0);
        c.fill_rrect(list, 4.0, TRACK);
        c.push_clip(list);
        for (i, (name, is_dir)) in entries.iter().enumerate() {
            let y = list.y + 4.0 + i as f32 * 20.0 - scroll;
            if y + 20.0 < list.y || y > list.bottom() {
                continue;
            }
            let r = Rect::new(list.x + 4.0, y, list.w - 8.0, 19.0);
            let act = Act::Entry(i);
            if self.hover == Some(act) {
                c.fill_rrect(r, 3.0, EDGE);
            }
            c.text_clip(small, r.x + 8.0, y + 3.0, r.w - 16.0, if *is_dir { ACCENT } else { TEXT }, &if *is_dir { format!("{name}/") } else { name.clone() });
            self.hits.push((r.intersect(&list), act));
        }
        if entries.is_empty() {
            c.text(small, list.x + 12.0, list.y + 10.0, FAINT, "nothing here");
        }
        c.pop_clip();
    }

    // ----- actions

    fn open_browser(&mut self, purpose: Purpose) {
        let last = last_dir().lock().ok().and_then(|d| d.clone());
        let voices = voices_dir();
        let dir = last.or_else(|| (purpose == Purpose::Voice && voices.is_dir()).then_some(voices)).or_else(home).unwrap_or_else(|| PathBuf::from("/"));
        self.go(dir, purpose);
    }

    fn go(&mut self, dir: PathBuf, purpose: Purpose) {
        if let Ok(mut l) = last_dir().lock() {
            *l = Some(dir.clone());
        }
        let entries = list_dir(&dir, purpose);
        self.browser = Some(Browser { dir, entries, scroll: 0.0, purpose });
    }

    fn start_job(&mut self, path: PathBuf) {
        if self.job.is_some() {
            self.note = "wait for the analysis in progress".into();
            return;
        }
        let (tx, rx) = channel();
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let _ = tx.send(shared.voice_from_file(&path));
        });
        self.job = Some(Job { name, rx });
    }

    fn poll_job(&mut self) {
        let Some(job) = &self.job else { return };
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the analysis stopped".into()),
        };
        self.job = None;
        self.note = match result {
            Ok(p) => format!("voice taken from {}", p.name),
            Err(e) => e,
        };
        self.profile = self.shared.profile();
    }

    fn out_dir(&self) -> PathBuf {
        self.out_dir.clone().unwrap_or_else(voices_dir)
    }

    fn choose(&mut self, i: usize) {
        let Some(b) = &self.browser else { return };
        let Some((name, is_dir)) = b.entries.get(i).cloned() else { return };
        let (path, purpose) = (b.dir.join(&name), b.purpose);
        if is_dir {
            self.go(path, purpose);
            return;
        }
        match purpose {
            Purpose::Lyric => match std::fs::read_to_string(&path) {
                Ok(t) => {
                    self.shared.set_lyric(&t);
                    self.note = format!("lyric: {name}");
                    self.browser = None;
                }
                Err(e) => self.note = e.to_string(),
            },
            Purpose::Voice => {
                self.browser = None;
                if name.to_ascii_lowercase().ends_with(".evoice") {
                    match std::fs::read_to_string(&path) {
                        Ok(t) => {
                            let (p, _) = Profile::from_text(&t);
                            self.shared.set_profile(p);
                            self.profile = self.shared.profile();
                            self.note = format!("voice: {name}");
                        }
                        Err(e) => self.note = e.to_string(),
                    }
                } else {
                    self.start_job(path);
                }
            }
        }
    }

    fn save_voice(&mut self) {
        let dir = self.out_dir();
        let _ = std::fs::create_dir_all(&dir);
        let clean: String = self.profile.name.chars().map(|ch| if ch.is_alphanumeric() || " -_".contains(ch) { ch } else { '_' }).collect();
        let clean = if clean.is_empty() { "voice".to_string() } else { clean };
        let mut path = dir.join(format!("{clean}.evoice"));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{clean} {n}.evoice"));
            n += 1;
        }
        self.note = match std::fs::write(&path, self.profile.to_text()) {
            Ok(()) => format!("saved {}", path.display()),
            Err(e) => format!("could not save: {e}"),
        };
    }

    // ----- events

    fn snap_pitch(&self, p: i32) -> u8 {
        let p = p.clamp(LO, HI) as u8;
        if self.score.snap { self.score.snapped(p) } else { p }
    }

    fn snap_time(b: f32) -> f32 {
        (b / GRID).round() * GRID
    }

    fn down(&mut self, x: f32, y: f32, right: bool, dbl: bool) -> bool {
        let Some(a) = self.at(x, y) else { return false };
        match a {
            Act::Param(_) => self.logic.down(x, y, right, dbl && !right),
            Act::Tab(s) => {
                self.sample_tab = s;
                true
            }
            Act::Knob(i) => {
                if dbl {
                    let d = os_dsp::voice::Voicing::default().get(i);
                    self.edit_voice(|p| p.v.set(i, d));
                } else {
                    self.drag = Drag::Knob { idx: i, y0: y, n0: to_norm(i, self.profile.v.get(i)) };
                }
                true
            }
            Act::VibSync => {
                let cur = VIB_DIVS.iter().position(|d| *d == self.profile.v.vib_div).unwrap_or(0);
                let next = VIB_DIVS[(cur + if right { VIB_DIVS.len() - 1 } else { 1 }) % VIB_DIVS.len()];
                self.edit_voice(|p| p.v.vib_div = next);
                true
            }
            Act::Files => {
                self.open_browser(Purpose::Voice);
                true
            }
            Act::LyricFile => {
                self.open_browser(Purpose::Lyric);
                true
            }
            Act::SaveVoice => {
                self.save_voice();
                true
            }
            Act::Entry(i) => {
                self.choose(i);
                true
            }
            Act::Up => {
                if let Some((parent, p)) = self.browser.as_ref().and_then(|b| b.dir.parent().map(|d| (d.to_path_buf(), b.purpose))) {
                    self.go(parent, p);
                }
                true
            }
            Act::Close => {
                self.browser = None;
                true
            }
            Act::Scale => {
                let all = Scale::ALL;
                let i = all.iter().position(|s| *s == self.score.scale).unwrap_or(0);
                let next = all[(i + if right { all.len() - 1 } else { 1 }) % all.len()];
                self.edit_notes(|s| s.scale = next);
                true
            }
            Act::Root => {
                let d = if right { 11 } else { 1 };
                self.edit_notes(|s| s.scale_root = (s.scale_root + d) % 12);
                true
            }
            Act::Snap => {
                self.edit_notes(|s| s.snap = !s.snap);
                true
            }
            Act::Bars => {
                let cur = GRID_BARS.iter().position(|b| *b == self.score.bars).unwrap_or(2);
                let next = GRID_BARS[(cur + if right { GRID_BARS.len() - 1 } else { 1 }) % GRID_BARS.len()];
                self.edit_notes(|s| {
                    s.bars = next;
                    let end = s.beats();
                    s.notes.retain(|n| n.start < end);
                    for n in &mut s.notes {
                        n.len = n.len.min(end - n.start);
                    }
                });
                true
            }
            Act::Flow => {
                self.flow = (self.flow + if right { FLOWS.len() - 1 } else { 1 }) % FLOWS.len();
                true
            }
            Act::Seed => {
                self.seed = if right { self.seed.saturating_sub(1).max(1) } else { self.seed + 1 };
                true
            }
            Act::Generate => {
                let (flow, seed) = (FLOWS[self.flow], self.seed);
                let bars = self.score.bars;
                self.edit_notes(|s| s.generate(flow, bars, 69, seed));
                self.note = format!("{flow}, seed {seed}");
                true
            }
            Act::Clear => {
                self.edit_notes(|s| s.notes.clear());
                true
            }
            Act::Spread => {
                let lyric = self.shared.lyric();
                let mut n = 0;
                self.edit_notes(|s| n = s.distribute_lyric(0, &lyric));
                self.note = format!("{n} notes got a syllable");
                true
            }
            Act::Grid => self.grid_down(x, y, right, dbl),
        }
    }

    fn grid_down(&mut self, x: f32, y: f32, right: bool, dbl: bool) -> bool {
        let hit = self.note_at(x, y);
        if right {
            if let Some(i) = hit {
                self.score.notes.remove(i);
                self.push_score();
                self.score = self.shared.score();
                self.sel = None;
            }
            return true;
        }
        match hit {
            Some(i) => {
                self.sel = Some(i);
                let n = &self.score.notes[i];
                let r = self.note_rect(n);
                self.drag = if x > r.right() - 6.0 && r.w > 12.0 {
                    Drag::Resize { idx: i }
                } else {
                    Drag::Move { idx: i, dx: self.beat_at(x) - n.start, dp: Self::pitch_at(y) - n.pitch as i32 }
                };
            }
            None if dbl => {
                let start = Self::snap_time(self.beat_at(x)).clamp(0.0, self.score.beats() - GRID);
                let pitch = self.snap_pitch(Self::pitch_at(y));
                let len = 1.0f32.min(self.score.beats() - start);
                self.score.notes.push(ScoreNote { start, len, pitch, vel: 0.8, text: String::new() });
                self.push_score();
                self.score = self.shared.score();
                self.sel = self.score.notes.iter().position(|n| n.start == start && n.pitch == pitch);
            }
            None => self.sel = None,
        }
        true
    }

    fn moved(&mut self, x: f32, y: f32, shift: bool) -> bool {
        if self.logic.dragging() {
            return self.logic.moved(x, y, shift);
        }
        match self.drag {
            Drag::Knob { idx, y0, n0 } => {
                let v = from_norm(idx, dragged(n0, y0 - y, shift));
                self.edit_voice(|p| p.v.set(idx, v));
                return true;
            }
            Drag::Move { idx, dx, dp } => {
                let beats = self.score.beats();
                let start = Self::snap_time(self.beat_at(x) - dx);
                let pitch = self.snap_pitch(Self::pitch_at(y) - dp);
                if let Some(n) = self.score.notes.get_mut(idx) {
                    n.start = start.clamp(0.0, (beats - n.len).max(0.0));
                    n.pitch = pitch;
                }
                self.push_score();
                return true;
            }
            Drag::Resize { idx } => {
                let beats = self.score.beats();
                let end = Self::snap_time(self.beat_at(x)).min(beats);
                if let Some(n) = self.score.notes.get_mut(idx) {
                    n.len = (end - n.start).max(GRID);
                }
                self.push_score();
                return true;
            }
            Drag::None => {}
        }
        let now = self.at(x, y);
        std::mem::replace(&mut self.hover, now) != now
    }

    fn up(&mut self) -> bool {
        let changed = self.logic.up();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::None => changed,
            Drag::Knob { .. } => true,
            Drag::Move { .. } | Drag::Resize { .. } => {
                self.score = self.shared.score();
                self.sel = None;
                true
            }
        }
    }

    fn wheel(&mut self, x: f32, y: f32, notches: f32, shift: bool) -> bool {
        if let Some(b) = &mut self.browser {
            let max = (b.entries.len() as f32 * 20.0 - 340.0).max(0.0);
            b.scroll = (b.scroll - notches * 40.0).clamp(0.0, max);
            return true;
        }
        match self.at(x, y) {
            Some(Act::Param(_)) => self.logic.wheel(x, y, notches, shift),
            Some(Act::Knob(i)) => {
                let v = from_norm(i, to_norm(i, self.profile.v.get(i)) + notches * if shift { 0.002 } else { 0.02 });
                self.edit_voice(|p| p.v.set(i, v));
                true
            }
            Some(Act::Grid) => {
                if let Some(i) = self.note_at(x, y) {
                    let d = notches * if shift { 0.01 } else { 0.05 };
                    self.score.notes[i].vel = (self.score.notes[i].vel + d).clamp(0.05, 1.0);
                    self.push_score();
                    self.score = self.shared.score();
                    return true;
                }
                false
            }
            _ => false,
        }
    }
}

impl App for VoiceUi {
    fn size(&self) -> (u32, u32) {
        (W, H)
    }

    fn paint(&mut self, c: &mut Canvas) {
        self.draw(c);
    }

    fn event(&mut self, ev: &Event) -> bool {
        match *ev {
            Event::Down { x, y, right, dbl, .. } => self.down(x, y, right, dbl),
            Event::Move { x, y, shift } => self.moved(x, y, shift),
            Event::Up => self.up(),
            Event::Wheel { x, y, notches, shift } => self.wheel(x, y, notches, shift),
            Event::Leave => {
                if self.drag == Drag::None && !self.logic.dragging() {
                    return std::mem::take(&mut self.hover).is_some();
                }
                false
            }
        }
    }

    fn tick(&mut self) -> bool {
        self.logic.settle();
        self.poll_job();
        true
    }
}

/// The editor of an Eros Voice instance.
pub fn new(params: Arc<VoiceParams>, shared: Arc<Shared>) -> AppEditor {
    AppEditor::new((W, H), Arc::new(move |ctx| Box::new(VoiceUi::new(params.clone(), shared.clone(), Some(ctx)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nice_plug::prelude::Params;
    use std::sync::RwLock;

    fn ui() -> VoiceUi {
        let params = Arc::new(VoiceParams::default());
        let shared = Arc::new(Shared::new(Arc::new(RwLock::new(String::new())), Arc::new(RwLock::new(String::new())), Arc::new(RwLock::new(String::new()))));
        let mut ui = VoiceUi::new(params, shared, None);
        redraw(&mut ui);
        ui
    }

    fn redraw(ui: &mut VoiceUi) {
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        ui.draw(&mut c);
        if let Ok(path) = std::env::var("EROS_VOICE_PICTURE") {
            let (w, h) = (W as usize, H as usize);
            let mut px = vec![0u32; w * h];
            c.copy_to_xrgb(&mut px);
            let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
            let _ = std::fs::write(format!("{path}{}.raw", if ui.sample_tab { "-sample" } else { "-timbre" }), bytes);
        }
    }

    fn find(ui: &VoiceUi, f: impl Fn(&Act) -> bool) -> Rect {
        ui.hits.iter().find(|(_, a)| f(a)).unwrap_or_else(|| panic!("no such control")).0
    }

    fn click_on(ui: &mut VoiceUi, f: impl Fn(&Act) -> bool) {
        let r = find(ui, f);
        ui.down(r.cx(), r.cy(), false, false);
        ui.up();
        redraw(ui);
    }

    #[test]
    fn every_control_of_both_tabs_is_inside_the_window() {
        let mut ui = ui();
        for tab in [false, true] {
            click_on(&mut ui, |a| *a == Act::Tab(tab));
            for (r, a) in &ui.hits {
                assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= W as f32 && r.bottom() <= H as f32, "{a:?} {r:?}");
            }
        }
        let all: std::collections::HashSet<String> = crate::VoiceParams::default().param_map().into_iter().map(|(id, _, _)| id).collect();
        click_on(&mut ui, |a| *a == Act::Tab(false));
        for (_, a) in &ui.hits {
            if let Act::Param(id) = a {
                assert!(all.contains(*id), "{id}");
            }
        }
    }

    #[test]
    fn a_knob_changes_the_voice() {
        let mut ui = ui();
        let r = find(&ui, |a| *a == Act::Knob(1));
        let before = ui.shared.profile().v.breath;
        ui.down(r.cx(), r.cy(), false, false);
        ui.moved(r.cx(), r.cy() - 40.0, false);
        ui.up();
        assert!(ui.shared.profile().v.breath > before);
        click_on(&mut ui, |a| *a == Act::VibSync);
        assert_eq!(ui.shared.profile().v.vib_div, 1.0);
    }

    #[test]
    fn notes_are_added_moved_resized_and_deleted_on_the_grid() {
        let mut ui = ui();
        click_on(&mut ui, |a| *a == Act::Tab(true));
        let (x, y) = (ui.x_of(1.0) + 2.0, VoiceUi::y_of(69) + 2.0);
        ui.down(x, y, false, true);
        ui.up();
        redraw(&mut ui);
        let sc = ui.shared.score();
        assert_eq!(sc.notes.len(), 1);
        assert_eq!(sc.notes[0].start, 1.0);
        assert!(sc.in_scale(sc.notes[0].pitch), "snap keeps it in the scale");
        // move it two beats later
        let p0 = sc.notes[0].pitch as i32;
        let (nx, ny) = (ui.x_of(1.0) + 2.0, VoiceUi::y_of(p0) + 2.0);
        ui.down(nx, ny, false, false);
        ui.moved(nx + ui.x_of(2.0) - ui.x_of(0.0), ny, false);
        ui.up();
        assert_eq!(ui.shared.score().notes[0].start, 3.0);
        // resize from the right edge
        let n = ui.shared.score().notes[0].clone();
        let r = ui.note_rect(&n);
        ui.down(r.right() - 2.0, r.cy(), false, false);
        ui.moved(r.right() + ui.x_of(1.0) - ui.x_of(0.0), r.cy(), false);
        ui.up();
        assert_eq!(ui.shared.score().notes[0].len, 2.0);
        // delete
        let n = ui.shared.score().notes[0].clone();
        let r = ui.note_rect(&n);
        ui.down(r.x + 3.0, r.cy(), true, false);
        assert!(ui.shared.score().notes.is_empty());
    }

    #[test]
    fn the_generator_fills_the_grid_and_the_lyric_is_spread_over_the_notes() {
        let mut ui = ui();
        click_on(&mut ui, |a| *a == Act::Tab(true));
        click_on(&mut ui, |a| *a == Act::Generate);
        let n = ui.shared.score().notes.len();
        assert!(n > 4);
        ui.shared.set_lyric("la mi so");
        click_on(&mut ui, |a| *a == Act::Spread);
        let sc = ui.shared.score();
        assert_eq!(sc.notes[0].text, "la");
        assert_eq!(sc.notes[2].text, "so");
        assert!(sc.notes.iter().skip(3).all(|n| n.text.is_empty()));
        click_on(&mut ui, |a| *a == Act::Clear);
        assert!(ui.shared.score().notes.is_empty());
    }

    #[test]
    fn a_voice_is_saved_and_the_browser_lists_it() {
        let mut ui = ui();
        let d = std::env::temp_dir().join(format!("eros-voice-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        ui.out_dir = Some(d.clone());
        click_on(&mut ui, |a| *a == Act::SaveVoice);
        let files: Vec<_> = list_dir(&d, Purpose::Voice);
        assert_eq!(files.len(), 1, "{}", ui.note);
        assert!(files[0].0.ends_with(".evoice"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
