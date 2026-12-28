// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Drum's editor: a 4x4 grid of pads (pad 1 bottom left) that light while they sound, and a column for the selected
//! pad: its category, the shape of its sound drawn from the engine itself, the knobs that matter for that category, and
//! the host's volume and pan. Click a pad to hear and select it. "Audio..." turns a recording into the pad's sound (the work runs
//! on another thread; the pad shows a dot meanwhile). "Save sound" writes `.edrum`, "Save kit" writes `.edrumkit` into the kits folder,
//! and "-> DrumPad" writes the kit as samples for Eros DrumPad. Drag a knob up or down (Shift: fine), double-click to reset.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};

use nice_plug::context::gui::GuiContext;
use nice_plug::prelude::Params;
use os_dsp::drumsynth::{self as ds, render_sound, Category, DrumKit, Patch, BASE_NOTE, INFO, OUTS, PADS};
use os_panel::app::{App, AppEditor, Event};
use os_panel::{dragged, Hit, Logic};
use os_theme::Color;
use os_ui::{Canvas, Font, Rect};

use crate::{DrumParams, Shared};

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
const ACCENT: Color = Color::rgb(0xe8604c);
const LIT: Color = Color::rgb(0xffa08c);
const WAVE: Color = Color::rgb(0xe8a04c);

const GRID_X: f32 = 14.0;
const GRID_Y: f32 = 66.0;
const PAD_W: f32 = 128.0;
const PAD_H: f32 = 108.0;
const GAP: f32 = 8.0;
const SIDE_X: f32 = 572.0;
const SIDE_W: f32 = 294.0;
const KNOB: f32 = 46.0;
const ROW: f32 = 22.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Pad(usize),
    Param(&'static str),
    /// A knob of the selected pad's sound (index into the sound's numbers).
    Knob(usize),
    Category,
    Melodic,
    Choke,
    Out,
    Audition,
    Audio,
    SaveSound,
    SaveKit,
    ToDrumPad,
    Files,
    Entry(usize),
    Up,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    Knob { idx: usize, y0: f32, n0: f32 },
}

/// The numbers that matter for a category (the engine ignores the others).
fn knobs_for(c: Category) -> &'static [usize] {
    use ds::*;
    match c {
        Category::Kick | Category::Bass808 => &[TUNE, SWEEP, SWEEP_T, DECAY, TONE, CLICK, DRIVE, GLIDE],
        Category::Snare => &[TUNE, SWEEP, SWEEP_T, DECAY, BODY2, NOISE, CUT, RESO, CLICK, DRIVE],
        Category::Clap => &[DECAY, CUT, RESO, BURSTS, SPREAD, DRIVE],
        Category::HiHat | Category::OpenHat | Category::Cymbal => &[TUNE, DECAY, METAL, FM, NOISE, CUT, RESO, DRIVE],
        Category::Tom | Category::Perc | Category::Fx => &[TUNE, SWEEP, SWEEP_T, DECAY, TONE, FM, NOISE, CUT, RESO, CLICK, DRIVE],
    }
}

fn log_scaled(i: usize) -> bool {
    matches!(i, ds::TUNE | ds::CUT | ds::DECAY | ds::SWEEP_T | ds::SPREAD)
}

fn to_norm(i: usize, v: f32) -> f32 {
    let (lo, hi) = (INFO[i].min, INFO[i].max);
    if log_scaled(i) { ((v / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0) } else { ((v - lo) / (hi - lo)).clamp(0.0, 1.0) }
}

fn from_norm(i: usize, n: f32) -> f32 {
    let (lo, hi) = (INFO[i].min, INFO[i].max);
    let n = n.clamp(0.0, 1.0);
    let v = if log_scaled(i) { lo * (hi / lo).powf(n) } else { lo + (hi - lo) * n };
    if i == ds::BURSTS { v.round() } else { v }
}

fn value_text(i: usize, v: f32) -> String {
    match i {
        ds::TUNE | ds::CUT => format!("{v:.0} Hz"),
        ds::SWEEP => format!("{v:+.0} st"),
        ds::SWEEP_T | ds::DECAY | ds::SPREAD | ds::GLIDE => if v < 0.1 { format!("{:.0} ms", v * 1000.0) } else { format!("{v:.2} s") },
        ds::BODY2 | ds::METAL => format!("{v:.2}x"),
        ds::BURSTS => format!("{v:.0}"),
        _ => format!("{:.0} %", v * 100.0),
    }
}

fn note_name(key: u8) -> String {
    const N: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", N[(key % 12) as usize], key as i32 / 12 - 1)
}

fn pad_rect(n: usize) -> Rect {
    let (col, row) = (n % 4, 3 - n / 4);
    Rect::new(GRID_X + col as f32 * (PAD_W + GAP), GRID_Y + row as f32 * (PAD_H + GAP), PAD_W, PAD_H)
}

fn pad_ids() -> &'static Vec<[&'static str; 2]> {
    static IDS: OnceLock<Vec<[&'static str; 2]>> = OnceLock::new();
    IDS.get_or_init(|| {
        let map = DrumParams::default().param_map();
        let find = |stem: &str, n: usize| -> &'static str {
            let tail = format!("_{}", n + 1);
            let id = map.iter().map(|(id, _, _)| id).find(|id| id.starts_with(stem) && id.ends_with(&tail)).cloned().unwrap_or_default();
            Box::leak(id.into_boxed_str())
        };
        (0..PADS).map(|n| [find("vol", n), find("pan", n)]).collect()
    })
}

const AUDIO: [&str; 6] = ["wav", "flac", "ogg", "mp3", "aif", "aiff"];
const OWN: [&str; 2] = ["edrum", "edrumkit"];

fn list_dir(dir: &Path) -> Vec<(String, bool)> {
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
            (is_dir || AUDIO.contains(&ext.as_str()) || OWN.contains(&ext.as_str())).then_some((name, is_dir))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    v
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Where kits are kept: the folder Eros Drum's "Save kit" writes into, and where its browser opens.
pub fn kits_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".local/share"))).unwrap_or_else(|| PathBuf::from("."));
    base.join("eros-studio").join("drumkits")
}

fn last_dir() -> &'static Mutex<Option<PathBuf>> {
    static D: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(None))
}

struct Browser {
    dir: PathBuf,
    entries: Vec<(String, bool)>,
    scroll: f32,
}

/// A recording being turned into a sound.
struct Job {
    pad: usize,
    name: String,
    rx: Receiver<Result<Patch, String>>,
}

pub struct DrumUi {
    _params: Arc<DrumParams>,
    shared: Arc<Shared>,
    logic: Logic,
    kit: DrumKit,
    sel: usize,
    hits: Vec<(Rect, Act)>,
    drag: Drag,
    hover: Option<Act>,
    browser: Option<Browser>,
    job: Option<Job>,
    /// The shape of each pad's sound: (hash of the sound, length in s, 140 peaks).
    shapes: Vec<Option<(u64, f32, Vec<f32>)>>,
    note: String,
    /// Where files are written (set by tests).
    out_dir: Option<PathBuf>,
}

impl DrumUi {
    pub fn new(params: Arc<DrumParams>, shared: Arc<Shared>, ctx: Option<GuiContext>) -> DrumUi {
        let kit = shared.snapshot();
        let logic = Logic::new(&*params, ctx);
        DrumUi {
            _params: params,
            shared,
            logic,
            kit,
            sel: 0,
            hits: Vec::new(),
            drag: Drag::None,
            hover: None,
            browser: None,
            job: None,
            shapes: vec![None; PADS],
            note: String::new(),
            out_dir: None,
        }
    }

    fn edit(&mut self, f: impl FnOnce(&mut Patch)) {
        let sel = self.sel;
        self.shared.edit(|k| f(&mut k.pads[sel]));
        self.kit = self.shared.snapshot();
    }

    fn at(&self, x: f32, y: f32) -> Option<Act> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    /// The peaks of a pad's sound, drawn from the engine and kept while the sound stays the same.
    fn shape(&mut self, n: usize) -> (f32, Vec<f32>) {
        let p = &self.kit.pads[n];
        let mut h = DefaultHasher::new();
        p.to_text().hash(&mut h);
        let key = h.finish();
        if let Some((k, secs, v)) = &self.shapes[n]
            && *k == key
        {
            return (*secs, v.clone());
        }
        let (l, _) = render_sound(p, 24000.0);
        let bins = 140;
        let len = l.len().max(1);
        let v: Vec<f32> = (0..bins)
            .map(|b| {
                let (a, z) = (b * len / bins, ((b + 1) * len / bins).max(b * len / bins + 1).min(len));
                l.get(a..z).map_or(0.0, |s| s.iter().fold(0.0f32, |m, x| m.max(x.abs())))
            })
            .collect();
        let secs = l.len() as f32 / 24000.0;
        self.shapes[n] = Some((key, secs, v.clone()));
        (secs, v)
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
        self.kit = self.shared.snapshot();
        c.clear(BG);
        let big = Font::new(15);
        let small = Font::new(10);
        let mid = Font::new(12);
        c.fill_rect(Rect::new(0.0, 0.0, W as f32, 58.0), PANEL);
        c.text(big, 14.0, 15.0, TEXT, "Eros Drum");
        let kit_name = if self.kit.name.is_empty() { "untitled kit" } else { self.kit.name.as_str() };
        c.text_clip(mid, 112.0, 18.0, 150.0, DIM, kit_name);
        self.chip(c, Rect::new(270.0, 16.0, 56.0, ROW), "Files", None, Act::Files);
        self.chip(c, Rect::new(332.0, 16.0, 84.0, ROW), "Save sound", None, Act::SaveSound);
        self.chip(c, Rect::new(422.0, 16.0, 70.0, ROW), "Save kit", None, Act::SaveKit);
        self.chip(c, Rect::new(498.0, 16.0, 90.0, ROW), "-> DrumPad", None, Act::ToDrumPad);
        c.text_right(small, W as f32 - 90.0, 12.0, FAINT, &format!("{:.0} % cpu", self.shared.cpu() * 100.0));
        self.param_knob(c, W as f32 - 76.0, 0.0, "Master", "gain");
        if let Some(j) = &self.job {
            c.text_right(Font::new(10), W as f32 - 90.0, 36.0, ACCENT, &format!("analysing {}...", j.name));
        } else if !self.note.is_empty() {
            let note = self.note.clone();
            c.text_right(Font::new(10), W as f32 - 90.0, 36.0, DIM, &note);
        }

        let lit = self.shared.lit();
        for n in 0..PADS {
            let r = pad_rect(n);
            let p = self.kit.pads[n].clone();
            let on = lit >> n & 1 == 1;
            let sel = n == self.sel;
            c.fill_rrect(r, 6.0, if on { Color::rgb(0x4a2a24) } else { CARD });
            c.stroke_rrect(r, 6.0, if sel { 2.0 } else { 1.0 }, if on { LIT } else if sel { ACCENT } else { EDGE });
            c.text(small, r.x + 8.0, r.y + 7.0, FAINT, &format!("{}  {}", n + 1, note_name(BASE_NOTE + n as u8)));
            c.text_right(small, r.right() - 8.0, r.y + 7.0, DIM, p.category.name());
            c.text_clip(mid, r.x + 8.0, r.y + 22.0, r.w - 16.0, TEXT, &p.name);
            let (_, peaks) = self.shape(n);
            let (x0, y_mid, hh) = (r.x + 8.0, r.y + 76.0, 22.0);
            let step = (r.w - 16.0) / peaks.len() as f32;
            for (i, v) in peaks.iter().enumerate() {
                let h = (v.min(1.0) * hh).max(0.5);
                c.line(x0 + i as f32 * step, y_mid - h, x0 + i as f32 * step, y_mid + h, 1.0, if on { LIT } else { WAVE });
            }
            if self.job.as_ref().is_some_and(|j| j.pad == n) {
                c.fill_circle(r.right() - 12.0, r.bottom() - 12.0, 4.0, ACCENT);
            }
            self.hits.push((r, Act::Pad(n)));
        }

        // The selected pad
        c.fill_rrect(Rect::new(SIDE_X - 8.0, GRID_Y - 8.0, SIDE_W + 16.0, 4.0 * PAD_H + 3.0 * GAP + 16.0), 8.0, PANEL);
        let p = self.kit.pads[self.sel].clone();
        c.text_clip(mid, SIDE_X, GRID_Y, SIDE_W, TEXT, &format!("Pad {}  ·  {}", self.sel + 1, p.name));
        let wr = Rect::new(SIDE_X, GRID_Y + 22.0, SIDE_W, 56.0);
        c.fill_rrect(wr, 4.0, TRACK);
        let (secs, peaks) = self.shape(self.sel);
        let step = wr.w / peaks.len() as f32;
        for (i, v) in peaks.iter().enumerate() {
            let h = (v.min(1.0) * 24.0).max(0.5);
            c.line(wr.x + i as f32 * step, wr.cy() - h, wr.x + i as f32 * step, wr.cy() + h, 1.0, WAVE);
        }
        c.text_right(Font::new(9), wr.right() - 4.0, wr.bottom() - 11.0, FAINT, &format!("{secs:.2} s"));
        let by = GRID_Y + 86.0;
        let half = (SIDE_W - 8.0) / 2.0;
        self.chip(c, Rect::new(SIDE_X, by, half, ROW), &format!("Type: {}", p.category.name()), None, Act::Category);
        self.chip(c, Rect::new(SIDE_X + half + 8.0, by, half, ROW), "Audio...", None, Act::Audio);
        let step = KNOB + 12.0;
        let list = knobs_for(p.category);
        let k0 = by + 32.0;
        for (j, idx) in list.iter().enumerate() {
            let (row, col) = (j / 5, j % 5);
            let v = p.v[*idx];
            self.knob(c, SIDE_X + step * col as f32, k0 + row as f32 * 62.0, INFO[*idx].label, to_norm(*idx, v), &value_text(*idx, v), Act::Knob(*idx));
        }
        let rows = list.len().div_ceil(5) as f32;
        let hy = k0 + rows * 62.0 + 4.0;
        let ids = pad_ids()[self.sel];
        self.param_knob(c, SIDE_X, hy, "Volume", ids[0]);
        self.param_knob(c, SIDE_X + step, hy, "Pan", ids[1]);
        let cy = hy + 66.0;
        let group = |g: u8| if g == 0 { "none".to_string() } else { g.to_string() };
        self.chip(c, Rect::new(SIDE_X, cy, half, ROW), "Melodic", Some(p.melodic), Act::Melodic);
        self.chip(c, Rect::new(SIDE_X + half + 8.0, cy, half, ROW), &format!("Choke: {}", group(p.choke)), None, Act::Choke);
        self.chip(c, Rect::new(SIDE_X, cy + ROW + 6.0, half, ROW), &format!("Out: {}", if p.out == 0 { "main".to_string() } else { (p.out + 1).to_string() }), None, Act::Out);
        self.chip(c, Rect::new(SIDE_X + half + 8.0, cy + ROW + 6.0, half, ROW), "Hear", None, Act::Audition);

        if self.browser.is_some() {
            self.draw_browser(c);
        }
        self.logic.hits = self
            .hits
            .iter()
            .filter_map(|(r, a)| match a {
                Act::Param(id) => Some(Hit { id, r: *r, stepped: false }),
                _ => None,
            })
            .collect();
    }

    fn draw_browser(&mut self, c: &mut Canvas) {
        let area = Rect::new(GRID_X - 6.0, GRID_Y - 8.0, 4.0 * PAD_W + 3.0 * GAP + 12.0, 4.0 * PAD_H + 3.0 * GAP + 16.0);
        c.fill_rrect(area, 8.0, PANEL);
        c.stroke_rrect(area, 8.0, 1.0, ACCENT);
        let Some(b) = &self.browser else { return };
        let (dir, entries, scroll) = (b.dir.to_string_lossy().into_owned(), b.entries.clone(), b.scroll);
        let small = Font::new(11);
        c.text_clip(small, area.x + 12.0, area.y + 10.0, area.w - 120.0, TEXT, &format!("Recording for pad {}, a sound or a kit:  {dir}", self.sel + 1));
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
            let own = name.ends_with(".edrum") || name.ends_with(".edrumkit");
            c.text_clip(small, r.x + 8.0, y + 3.0, r.w - 16.0, if *is_dir { ACCENT } else if own { WAVE } else { TEXT }, &if *is_dir { format!("{name}/") } else { name.clone() });
            self.hits.push((r.intersect(&list), act));
        }
        if entries.is_empty() {
            c.text(small, list.x + 12.0, list.y + 10.0, FAINT, "no recordings, sounds or folders here");
        }
        c.pop_clip();
    }

    // ----- actions

    fn open_browser(&mut self) {
        let last = last_dir().lock().ok().and_then(|d| d.clone());
        let kits = kits_dir();
        let dir = last.or_else(|| kits.is_dir().then_some(kits)).or_else(home).unwrap_or_else(|| PathBuf::from("/"));
        self.go(dir);
    }

    fn go(&mut self, dir: PathBuf) {
        if let Ok(mut l) = last_dir().lock() {
            *l = Some(dir.clone());
        }
        let entries = list_dir(&dir);
        self.browser = Some(Browser { dir, entries, scroll: 0.0 });
    }

    /// Starts turning the recording at `path` into the selected pad's sound, on another thread.
    fn start_job(&mut self, path: PathBuf) {
        if self.job.is_some() {
            self.note = "wait for the analysis in progress".into();
            return;
        }
        let (tx, rx) = channel();
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        std::thread::spawn(move || {
            let _ = tx.send(crate::patch_from_file(&path));
        });
        self.job = Some(Job { pad: self.sel, name, rx });
    }

    /// Takes a finished analysis, if there is one.
    fn poll_job(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let result = match job.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("the analysis stopped".into()),
        };
        let pad = job.pad;
        self.job = None;
        match result {
            Ok(mut p) => {
                let (vol, pan, out) = (self.kit.pads[pad].v[ds::VOL], self.kit.pads[pad].v[ds::PAN], self.kit.pads[pad].out);
                p.v[ds::VOL] = vol;
                p.v[ds::PAN] = pan;
                p.out = out;
                self.note = format!("{} -> {} sound", p.name, p.category.name());
                self.shared.set_patch(pad, p);
                self.kit = self.shared.snapshot();
                self.shared.press(pad);
            }
            Err(e) => self.note = e,
        }
        true
    }

    fn out_dir(&self) -> PathBuf {
        self.out_dir.clone().unwrap_or_else(kits_dir)
    }

    fn write(&mut self, dir: &Path, name: &str, ext: &str, text: String) {
        let clean: String = name.chars().map(|ch| if ch.is_alphanumeric() || " -_".contains(ch) { ch } else { '_' }).collect();
        let clean = if clean.is_empty() { ext.to_string() } else { clean };
        let _ = std::fs::create_dir_all(dir);
        let mut path = dir.join(format!("{clean}.{ext}"));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{clean} {n}.{ext}"));
            n += 1;
        }
        self.note = match std::fs::write(&path, text) {
            Ok(()) => format!("saved {}", path.display()),
            Err(e) => format!("could not save: {e}"),
        };
    }

    fn choose(&mut self, i: usize) {
        let Some(b) = &self.browser else { return };
        let Some((name, is_dir)) = b.entries.get(i).cloned() else { return };
        let path = b.dir.join(&name);
        if is_dir {
            self.go(path);
            return;
        }
        let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
        let read = || std::fs::read_to_string(&path).map_err(|e| e.to_string());
        let sel = self.sel;
        let done = match ext.as_str() {
            "edrum" => read().map(|t| {
                let (mut p, _) = Patch::from_text(&t);
                let (vol, pan) = (self.kit.pads[sel].v[ds::VOL], self.kit.pads[sel].v[ds::PAN]);
                p.v[ds::VOL] = vol;
                p.v[ds::PAN] = pan;
                self.shared.set_patch(sel, p);
                self.shared.press(sel);
            }),
            "edrumkit" => read().and_then(|t| self.shared.set_kit_text(&t).map(|_| ())),
            _ => {
                self.browser = None;
                self.start_job(path);
                return;
            }
        };
        match done {
            Ok(()) => {
                self.note = format!("loaded {name}");
                self.browser = None;
                self.kit = self.shared.snapshot();
            }
            Err(e) => self.note = e,
        }
    }

    // ----- events

    fn down(&mut self, x: f32, y: f32, right: bool, dbl: bool) -> bool {
        let Some(a) = self.at(x, y) else { return false };
        match a {
            Act::Param(_) => self.logic.down(x, y, right, dbl && !right),
            Act::Pad(_) if self.browser.is_some() => false,
            Act::Pad(n) => {
                self.sel = n;
                if !right {
                    self.shared.press(n);
                }
                true
            }
            Act::Knob(i) => {
                if dbl {
                    let d = Patch::new(self.kit.pads[self.sel].category).v[i];
                    self.edit(|p| p.v[i] = d);
                } else {
                    let n0 = to_norm(i, self.kit.pads[self.sel].v[i]);
                    self.drag = Drag::Knob { idx: i, y0: y, n0 };
                }
                true
            }
            Act::Category => {
                self.edit(|p| {
                    let all = Category::ALL;
                    let i = all.iter().position(|c| *c == p.category).unwrap_or(0);
                    let next = all[if right { (i + all.len() - 1) % all.len() } else { (i + 1) % all.len() }];
                    // The new type starts from its own settings; the name, level, pan and output stay.
                    let mut np = Patch::new(next);
                    np.name = p.name.clone();
                    np.out = p.out;
                    np.v[ds::VOL] = p.v[ds::VOL];
                    np.v[ds::PAN] = p.v[ds::PAN];
                    *p = np;
                });
                true
            }
            Act::Melodic => {
                self.edit(|p| p.melodic = !p.melodic);
                true
            }
            Act::Choke => {
                self.edit(|p| p.choke = ((p.choke as usize + if right { 8 } else { 1 }) % 9) as u8);
                true
            }
            Act::Out => {
                self.edit(|p| p.out = ((p.out as usize + if right { OUTS - 1 } else { 1 }) % OUTS) as u8);
                true
            }
            Act::Audition => {
                self.shared.press(self.sel);
                true
            }
            Act::Audio | Act::Files => {
                self.open_browser();
                true
            }
            Act::SaveSound => {
                let p = self.kit.pads[self.sel].clone();
                let dir = self.out_dir().join("sounds");
                self.write(&dir, &p.name, "edrum", p.to_text());
                true
            }
            Act::SaveKit => {
                self.kit = self.shared.snapshot();
                let (dir, name, text) = (self.out_dir(), self.kit.name.clone(), self.kit.to_text());
                self.write(&dir, &name, "edrumkit", text);
                true
            }
            Act::ToDrumPad => {
                let name = if self.kit.name.is_empty() { "Eros Drum kit".to_string() } else { self.kit.name.clone() };
                let dir = self.out_dir().join("for DrumPad").join(&name);
                self.note = match self.shared.export_to_drumpad(&dir, 48000) {
                    Ok(f) => format!("for Eros DrumPad: {}", f.display()),
                    Err(e) => e,
                };
                true
            }
            Act::Entry(i) => {
                self.choose(i);
                true
            }
            Act::Up => {
                if let Some(parent) = self.browser.as_ref().and_then(|b| b.dir.parent()).map(Path::to_path_buf) {
                    self.go(parent);
                }
                true
            }
            Act::Close => {
                self.browser = None;
                true
            }
        }
    }

    fn moved(&mut self, x: f32, y: f32, shift: bool) -> bool {
        if self.logic.dragging() {
            return self.logic.moved(x, y, shift);
        }
        if let Drag::Knob { idx, y0, n0 } = self.drag {
            let v = from_norm(idx, dragged(n0, y0 - y, shift));
            self.edit(|p| p.v[idx] = v);
            return true;
        }
        let now = self.at(x, y);
        std::mem::replace(&mut self.hover, now) != now
    }

    fn up(&mut self) -> bool {
        let changed = self.logic.up();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Knob { .. } => true,
            Drag::None => changed,
        }
    }

    fn wheel(&mut self, x: f32, y: f32, notches: f32, shift: bool) -> bool {
        if let Some(b) = &mut self.browser {
            let max = (b.entries.len() as f32 * 20.0 - 300.0).max(0.0);
            b.scroll = (b.scroll - notches * 40.0).clamp(0.0, max);
            return true;
        }
        match self.at(x, y) {
            Some(Act::Param(_)) => self.logic.wheel(x, y, notches, shift),
            Some(Act::Knob(i)) => {
                let n = to_norm(i, self.kit.pads[self.sel].v[i]) + notches * if shift { 0.002 } else { 0.02 };
                let v = from_norm(i, n);
                self.edit(|p| p.v[i] = v);
                true
            }
            _ => false,
        }
    }
}

impl App for DrumUi {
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

/// The editor of an Eros Drum instance.
pub fn new(params: Arc<DrumParams>, shared: Arc<Shared>) -> AppEditor {
    AppEditor::new((W, H), Arc::new(move |ctx| Box::new(DrumUi::new(params.clone(), shared.clone(), Some(ctx)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use std::sync::RwLock;

    fn ui() -> DrumUi {
        let params = Arc::new(DrumParams::default());
        let shared = Arc::new(Shared::new(Arc::new(RwLock::new(String::new()))));
        let mut ui = DrumUi::new(params, shared, None);
        redraw(&mut ui);
        ui
    }

    fn redraw(ui: &mut DrumUi) {
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        ui.draw(&mut c);
    }

    fn find(ui: &DrumUi, f: impl Fn(&Act) -> bool) -> Rect {
        ui.hits.iter().find(|(_, a)| f(a)).unwrap_or_else(|| panic!("no such control")).0
    }

    fn click_on(ui: &mut DrumUi, f: impl Fn(&Act) -> bool) {
        let r = find(ui, f);
        ui.down(r.cx(), r.cy(), false, false);
        ui.up();
        redraw(ui);
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("eros-drum-ui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn every_pad_has_its_host_controls_and_every_control_is_inside_the_window() {
        let mut ui = ui();
        let all: std::collections::HashSet<String> = DrumParams::default().param_map().into_iter().map(|(id, _, _)| id).collect();
        for n in 0..PADS {
            for id in pad_ids()[n] {
                assert!(all.contains(id), "no parameter {id:?}");
            }
            ui.sel = n;
            redraw(&mut ui);
            for id in pad_ids()[n] {
                assert!(ui.hits.iter().any(|(_, a)| matches!(a, Act::Param(p) if p == &id)));
            }
            assert!(ui.hits.iter().all(|(r, _)| r.x >= 0.0 && r.y >= 0.0 && r.right() <= W as f32 && r.bottom() <= H as f32), "a control leaves the window (pad {n})");
        }
        // Each category shows its own knobs, and only those.
        for c in Category::ALL {
            ui.shared.edit(|k| k.pads[0].category = *c);
            ui.sel = 0;
            redraw(&mut ui);
            let n = ui.hits.iter().filter(|(_, a)| matches!(a, Act::Knob(_))).count();
            assert_eq!(n, knobs_for(*c).len(), "{}", c.name());
        }
    }

    #[test]
    fn a_pad_is_heard_and_selected_and_knobs_edit_only_that_sound() {
        let mut ui = ui();
        let r = pad_rect(4);
        ui.down(r.cx(), r.cy(), false, false);
        ui.up();
        assert_eq!(ui.sel, 4);
        assert_eq!(ui.shared.pads_on.load(Ordering::Relaxed), 1 << 4);
        redraw(&mut ui);
        let before = ui.shared.snapshot();
        let k = find(&ui, |a| matches!(a, Act::Knob(i) if *i == ds::DECAY));
        ui.down(k.cx(), k.cy(), false, false);
        ui.moved(k.cx(), k.cy() - 40.0, false);
        ui.up();
        let after = ui.shared.snapshot();
        assert!(after.pads[4].v[ds::DECAY] > before.pads[4].v[ds::DECAY]);
        assert_eq!(after.pads[3], before.pads[3]);
        // The picture of the sound follows: a longer decay is a longer sound.
        let (s1, _) = ui.shape(4);
        ui.shared.edit(|k| k.pads[4].v[ds::DECAY] = 0.05);
        redraw(&mut ui);
        let (s2, _) = ui.shape(4);
        assert!(s1 > s2 * 2.0, "{s1} {s2}");
        // Double click resets.
        let k = find(&ui, |a| matches!(a, Act::Knob(i) if *i == ds::DECAY));
        ui.down(k.cx(), k.cy(), false, true);
        ui.up();
        assert_eq!(ui.shared.snapshot().pads[4].v[ds::DECAY], Patch::new(ui.shared.snapshot().pads[4].category).v[ds::DECAY]);
    }

    #[test]
    fn the_type_chip_changes_the_engine_keeping_the_name_and_the_choke_and_out_chips_cycle() {
        let mut ui = ui();
        ui.shared.edit(|k| {
            k.pads[0].name = "Thump".into();
            k.pads[0].v[ds::VOL] = 0.4;
        });
        click_on(&mut ui, |a| matches!(a, Act::Category));
        let p = ui.shared.snapshot().pads[0].clone();
        assert_eq!((p.category, p.name.as_str(), p.v[ds::VOL]), (Category::Bass808, "Thump", 0.4));
        assert!(p.melodic, "an 808 comes melodic");
        click_on(&mut ui, |a| matches!(a, Act::Choke));
        click_on(&mut ui, |a| matches!(a, Act::Out));
        let p = ui.shared.snapshot().pads[0].clone();
        assert_eq!((p.choke, p.out), (1, 1));
        let r = find(&ui, |a| matches!(a, Act::Category));
        ui.down(r.cx(), r.cy(), true, false);
        ui.up();
        let p = ui.shared.snapshot().pads[0].clone();
        assert_eq!((p.category, p.choke, p.out), (Category::Kick, 0, 1), "a type starts from its own choke group; the output stays");
    }

    #[test]
    fn a_recording_becomes_a_sound_on_another_thread_and_the_pad_shows_it() {
        let d = tmp("audio");
        let (l, r) = render_sound(&Patch::new(Category::Clap), 48000.0);
        let inter: Vec<f32> = l.iter().zip(&r).flat_map(|(a, b)| [*a, *b]).collect();
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(d.join("hands.wav")).unwrap(), 48000, &inter).unwrap();
        std::fs::write(d.join("notes.txt"), "x").unwrap();
        let mut ui = ui();
        ui.sel = 9;
        ui.go(d.clone());
        redraw(&mut ui);
        let shown: Vec<_> = ui.browser.as_ref().unwrap().entries.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(shown, vec!["hands.wav"]);
        click_on(&mut ui, |a| matches!(a, Act::Entry(0)));
        assert!(ui.job.is_some() && ui.browser.is_none());
        redraw(&mut ui);
        let mut waited = 0;
        while ui.job.is_some() && waited < 200 {
            std::thread::sleep(std::time::Duration::from_millis(25));
            ui.tick();
            waited += 1;
        }
        assert!(ui.job.is_none(), "the analysis did not finish");
        let p = ui.shared.snapshot().pads[9].clone();
        assert_eq!((p.category, p.name.as_str()), (Category::Clap, "hands"));
        assert!(ui.note.contains("Clap"));
        // A file that is not audio ends with a message, not a stuck job.
        std::fs::write(d.join("bad.wav"), "no").unwrap();
        ui.go(d.clone());
        let i = ui.browser.as_ref().unwrap().entries.iter().position(|(n, _)| n == "bad.wav").unwrap();
        ui.choose(i);
        for _ in 0..200 {
            if ui.job.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
            ui.tick();
        }
        assert!(ui.job.is_none() && ui.note.contains("bad.wav"), "{}", ui.note);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sounds_and_kits_save_load_and_go_to_the_drumpad() {
        let d = tmp("files");
        let mut ui = ui();
        ui.out_dir = Some(d.clone());
        ui.shared.edit(|k| {
            k.name = "Trap".into();
            k.pads[1].name = "Sub".into();
        });
        ui.sel = 1;
        redraw(&mut ui);
        click_on(&mut ui, |a| matches!(a, Act::SaveSound));
        click_on(&mut ui, |a| matches!(a, Act::SaveKit));
        click_on(&mut ui, |a| matches!(a, Act::ToDrumPad));
        assert!(d.join("sounds/Sub.edrum").exists() && d.join("Trap.edrumkit").exists());
        assert!(d.join("for DrumPad/Trap/Trap.edrumkit").exists(), "{}", ui.note);
        // Load them back into a fresh editor.
        let mut other = ui_fresh();
        other.go(d.join("sounds"));
        other.sel = 5;
        let i = other.browser.as_ref().unwrap().entries.iter().position(|(n, _)| n == "Sub.edrum").unwrap();
        other.choose(i);
        assert_eq!(other.shared.snapshot().pads[5].name, "Sub");
        other.go(d.clone());
        let i = other.browser.as_ref().unwrap().entries.iter().position(|(n, _)| n == "Trap.edrumkit").unwrap();
        other.choose(i);
        assert_eq!(other.shared.snapshot().name, "Trap");
        assert_eq!(other.shared.snapshot().pads[1].name, "Sub");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn ui_fresh() -> DrumUi {
        ui()
    }

    #[test]
    fn a_picture_can_be_dumped() {
        let mut ui = ui();
        ui.shared.edit(|k| k.pads[2].name = "Rim snare".into());
        ui.sel = 2;
        redraw(&mut ui);
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        ui.draw(&mut c);
        let mut px = vec![0u32; (W * H) as usize];
        c.copy_to_xrgb(&mut px);
        let colors: std::collections::HashSet<u32> = px.iter().copied().collect();
        assert!(colors.len() > 20);
        if let Some(path) = std::env::var_os("EROS_DRUM_PICTURE") {
            let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
            std::fs::write(path, bytes).unwrap();
        }
    }
}
