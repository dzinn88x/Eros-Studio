// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros DrumPad's editor: a 4x4 grid of pads (pad 1 bottom left, like a drum machine) and a column for the selected pad
//! (waveform with its start / end, volume / pan / pitch, fades, ADSR, filter, choke groups, note repeat, output). Click a
//! pad to play and select it, double-click (or "Load") to pick its sound in the file list that covers the grid. Volume,
//! pan, pitch and the master gain are host parameters; the rest edits the kit through [`Shared::edit`]. Drag a knob up or
//! down (Shift: fine), double-click it to reset; click a chip for its next choice (right click: back).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use nice_plug::context::gui::GuiContext;
use nice_plug::prelude::Params;
use os_dsp::drumpad::{FilterKind, Kit, Pad, Repeat, BASE_NOTE, OUTS, PADS};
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
const ACCENT: Color = Color::rgb(0xf0a030);
const LIT: Color = Color::rgb(0xffd27a);
const WAVE: Color = Color::rgb(0x3fc4b0);

const GRID_X: f32 = 14.0;
const GRID_Y: f32 = 62.0;
const PAD_W: f32 = 128.0;
const PAD_H: f32 = 108.0;
const GAP: f32 = 8.0;
const SIDE_X: f32 = 572.0;
const SIDE_W: f32 = 294.0;
const KNOB: f32 = 46.0;
const ROW: f32 = 22.0;

/// Knobs that edit the kit (the host's controls are the `Act::Param`s).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    Start,
    End,
    FadeIn,
    FadeOut,
    Attack,
    Decay,
    Sustain,
    Release,
    Cutoff,
    Reso,
}

/// Choices (chips) and switches.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Filter,
    Repeat,
    Group,
    CutBy,
    Out,
    Reverse,
    Gate,
    CutSelf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Pad(usize),
    Param(&'static str),
    Knob(Field),
    Pick(Pick),
    Load,
    Clear,
    /// A row of the file list (index into the entries shown).
    Entry(usize),
    Up,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    Pad(usize),
    Knob { field: Field, y0: f32, n0: f32 },
}

/// A host parameter's id for each pad's volume, pan and pitch.
fn pad_ids() -> &'static Vec<[&'static str; 3]> {
    static IDS: OnceLock<Vec<[&'static str; 3]>> = OnceLock::new();
    IDS.get_or_init(|| {
        let map = DrumParams::default().param_map();
        let find = |stem: &str, n: usize| -> &'static str {
            let tail = format!("_{}", n + 1);
            let id = map.iter().map(|(id, _, _)| id).find(|id| id.starts_with(stem) && id.ends_with(&tail)).cloned().unwrap_or_default();
            Box::leak(id.into_boxed_str())
        };
        (0..PADS).map(|n| [find("vol", n), find("pan", n), find("pitch", n)]).collect()
    })
}

const AUDIO: [&str; 6] = ["wav", "flac", "ogg", "mp3", "aif", "aiff"];

/// What the file list shows for `dir`: folders first, then the sounds, each by name.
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
            let dir = e.file_type().ok()?.is_dir() || (e.file_type().ok()?.is_symlink() && e.path().is_dir());
            let sound = e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| AUDIO.contains(&x.to_ascii_lowercase().as_str()));
            (dir || sound).then_some((name, dir))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    v
}

/// Where the file list opened last (shared by every instance in this process).
fn last_dir() -> &'static Mutex<Option<PathBuf>> {
    static D: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(None))
}

struct Browser {
    dir: PathBuf,
    entries: Vec<(String, bool)>,
    scroll: f32,
}

pub struct DrumUi {
    _params: Arc<DrumParams>,
    shared: Arc<Shared>,
    logic: Logic,
    kit: Kit,
    sel: usize,
    hits: Vec<(Rect, Act)>,
    drag: Drag,
    hover: Option<Act>,
    mouse: (f32, f32),
    browser: Option<Browser>,
    /// A pad's waveform outline, kept while its sample stays the same one.
    peaks: Vec<Option<(usize, Vec<f32>)>>,
    note: String,
}

fn note_name(key: u8) -> String {
    const N: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", N[(key % 12) as usize], key as i32 / 12 - 1)
}

fn pad_rect(n: usize) -> Rect {
    let (col, row) = (n % 4, 3 - n / 4);
    Rect::new(GRID_X + col as f32 * (PAD_W + GAP), GRID_Y + row as f32 * (PAD_H + GAP), PAD_W, PAD_H)
}

/// A knob's position (0..1) and text for a pad's field.
fn field_get(p: &Pad, f: Field) -> (f32, String) {
    let s = |v: f32| format!("{:.2} s", v);
    match f {
        Field::Start => (p.start, format!("{:.0} %", p.start * 100.0)),
        Field::End => (p.end, format!("{:.0} %", p.end * 100.0)),
        Field::FadeIn => ((p.fade_in / 2.0).clamp(0.0, 1.0), s(p.fade_in)),
        Field::FadeOut => ((p.fade_out / 2.0).clamp(0.0, 1.0), s(p.fade_out)),
        Field::Attack => ((p.adsr.attack / 2.0).clamp(0.0, 1.0).sqrt(), s(p.adsr.attack)),
        Field::Decay => ((p.adsr.decay / 2.0).clamp(0.0, 1.0).sqrt(), s(p.adsr.decay)),
        Field::Sustain => (p.adsr.sustain, format!("{:.0} %", p.adsr.sustain * 100.0)),
        Field::Release => ((p.adsr.release / 2.0).clamp(0.0, 1.0).sqrt(), s(p.adsr.release)),
        Field::Cutoff => ((p.cutoff / 20.0).ln() / (1000f32).ln(), if p.cutoff >= 1000.0 { format!("{:.1} k", p.cutoff / 1000.0) } else { format!("{:.0} Hz", p.cutoff) }),
        Field::Reso => (p.reso, format!("{:.0} %", p.reso * 100.0)),
    }
}

fn field_set(p: &mut Pad, f: Field, n: f32) {
    let n = n.clamp(0.0, 1.0);
    match f {
        Field::Start => p.start = n,
        Field::End => p.end = n,
        Field::FadeIn => p.fade_in = n * 2.0,
        Field::FadeOut => p.fade_out = n * 2.0,
        Field::Attack => p.adsr.attack = n * n * 2.0,
        Field::Decay => p.adsr.decay = n * n * 2.0,
        Field::Sustain => p.adsr.sustain = n,
        Field::Release => p.adsr.release = n * n * 2.0,
        Field::Cutoff => p.cutoff = 20.0 * (1000f32).powf(n),
        Field::Reso => p.reso = n,
    }
}

fn field_label(f: Field) -> &'static str {
    match f {
        Field::Start => "Start",
        Field::End => "End",
        Field::FadeIn => "Fade in",
        Field::FadeOut => "Fade out",
        Field::Attack => "Atk",
        Field::Decay => "Dec",
        Field::Sustain => "Sus",
        Field::Release => "Rel",
        Field::Cutoff => "Cutoff",
        Field::Reso => "Reso",
    }
}

fn default_field(f: Field) -> f32 {
    let d = Pad::default();
    field_get(&d, f).0
}

fn pick_text(p: &Pad, k: Pick) -> String {
    let group = |g: u8| if g == 0 { "none".to_string() } else { g.to_string() };
    match k {
        Pick::Filter => format!("Filter: {}", p.filter.name()),
        Pick::Repeat => format!("Repeat: {}", p.repeat.name()),
        Pick::Group => format!("Group: {}", group(p.group)),
        Pick::CutBy => format!("Cut by: {}", group(p.cut_by)),
        Pick::Out => format!("Out: {}", if p.out == 0 { "main".to_string() } else { (p.out + 1).to_string() }),
        Pick::Reverse => "Reverse".into(),
        Pick::Gate => "Gate".into(),
        Pick::CutSelf => "Cut self".into(),
    }
}

fn pick_on(p: &Pad, k: Pick) -> Option<bool> {
    match k {
        Pick::Reverse => Some(p.reverse),
        Pick::Gate => Some(p.gate),
        Pick::CutSelf => Some(p.cut_itself),
        _ => None,
    }
}

/// The choice after (or before) the current one.
fn pick_step(p: &mut Pad, k: Pick, back: bool) {
    fn cycle(v: usize, n: usize, back: bool) -> usize {
        if back { (v + n - 1) % n } else { (v + 1) % n }
    }
    match k {
        Pick::Filter => {
            let i = FilterKind::ALL.iter().position(|x| *x == p.filter).unwrap_or(0);
            p.filter = FilterKind::ALL[cycle(i, FilterKind::ALL.len(), back)];
        }
        Pick::Repeat => {
            let i = Repeat::ALL.iter().position(|x| *x == p.repeat).unwrap_or(0);
            p.repeat = Repeat::ALL[cycle(i, Repeat::ALL.len(), back)];
        }
        Pick::Group => p.group = cycle(p.group as usize, 9, back) as u8,
        Pick::CutBy => p.cut_by = cycle(p.cut_by as usize, 9, back) as u8,
        Pick::Out => p.out = cycle(p.out as usize, OUTS, back) as u8,
        Pick::Reverse => p.reverse = !p.reverse,
        Pick::Gate => p.gate = !p.gate,
        Pick::CutSelf => p.cut_itself = !p.cut_itself,
    }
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
            mouse: (0.0, 0.0),
            browser: None,
            peaks: vec![None; PADS],
            note: String::new(),
        }
    }

    fn edit(&mut self, f: impl FnOnce(&mut Pad)) {
        let sel = self.sel;
        self.shared.edit(|k| f(&mut k.pads[sel]));
        self.kit = self.shared.snapshot();
    }

    fn at(&self, x: f32, y: f32) -> Option<Act> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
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
        self.hits.push((Rect::new(x, y, KNOB + 8.0, 58.0), act));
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

    /// The outline of pad `n`'s sound (peaks of `bins` slices), cached.
    fn outline(&mut self, n: usize, bins: usize) -> Vec<f32> {
        let Some(clip) = self.kit.pads[n].clip.clone() else { return Vec::new() };
        let key = Arc::as_ptr(&clip) as usize ^ bins;
        if let Some((k, v)) = &self.peaks[n]
            && *k == key
        {
            return v.clone();
        }
        let len = clip.frames().max(1);
        let v: Vec<f32> = (0..bins)
            .map(|b| {
                let (a, z) = (b * len / bins, ((b + 1) * len / bins).max(b * len / bins + 1).min(len));
                (a..z).map(|i| clip.left[i].abs().max(clip.right[i].abs())).fold(0.0, f32::max)
            })
            .collect();
        self.peaks[n] = Some((key, v.clone()));
        v
    }

    fn draw(&mut self, c: &mut Canvas) {
        self.hits.clear();
        self.kit = self.shared.snapshot();
        c.clear(BG);
        let big = Font::new(15);
        let small = Font::new(10);
        let mid = Font::new(12);
        // Header
        c.fill_rect(Rect::new(0.0, 0.0, W as f32, 58.0), PANEL);
        c.text(big, 14.0, 15.0, TEXT, "Eros DrumPad");
        let kit_name = if self.kit.name.is_empty() { "untitled kit" } else { self.kit.name.as_str() };
        c.text(mid, 130.0, 18.0, DIM, kit_name);
        c.text_right(small, W as f32 - 90.0, 12.0, FAINT, &format!("{:.0} % cpu", self.shared.cpu() * 100.0));
        if !self.note.is_empty() {
            let note = self.note.clone();
            c.text_clip(small, 330.0, 20.0, 300.0, ACCENT, &note);
        }
        self.param_knob(c, W as f32 - 76.0, 0.0, "Master", "gain");

        // Pads
        let lit = self.shared.lit();
        for n in 0..PADS {
            let r = pad_rect(n);
            let p = &self.kit.pads[n];
            let on = lit >> n & 1 == 1;
            let sel = n == self.sel;
            c.fill_rrect(r, 6.0, if on { Color::rgb(0x4a3a1c) } else { CARD });
            c.stroke_rrect(r, 6.0, if sel { 2.0 } else { 1.0 }, if on { LIT } else if sel { ACCENT } else { EDGE });
            c.text(small, r.x + 8.0, r.y + 7.0, FAINT, &format!("{}  {}", n + 1, note_name(BASE_NOTE + n as u8)));
            let name = if p.name.is_empty() { "empty".to_string() } else { p.name.clone() };
            c.text_clip(mid, r.x + 8.0, r.y + 22.0, r.w - 16.0, if p.clip.is_some() { TEXT } else { FAINT }, &name);
            if p.clip.is_some() {
                let bins = 56;
                let o = self.outline(n, bins);
                let (x0, mid_y, hh) = (r.x + 8.0, r.y + 74.0, 24.0);
                let step = (r.w - 16.0) / bins as f32;
                for (i, v) in o.iter().enumerate() {
                    let h = (v.min(1.0) * hh).max(0.5);
                    c.line(x0 + i as f32 * step, mid_y - h, x0 + i as f32 * step, mid_y + h, 1.0, if on { LIT } else { WAVE });
                }
            }
            self.hits.push((r, Act::Pad(n)));
        }

        // The selected pad
        c.fill_rrect(Rect::new(SIDE_X - 8.0, GRID_Y - 8.0, SIDE_W + 16.0, 4.0 * PAD_H + 3.0 * GAP + 16.0), 8.0, PANEL);
        let p = self.kit.pads[self.sel].clone();
        let title = format!("Pad {}  ·  key {}{}", self.sel + 1, note_name(BASE_NOTE + self.sel as u8), if p.name.is_empty() { String::new() } else { format!("  ·  {}", p.name) });
        c.text_clip(mid, SIDE_X, GRID_Y, SIDE_W, TEXT, &title);
        // Waveform with start and end
        let wr = Rect::new(SIDE_X, GRID_Y + 22.0, SIDE_W, 56.0);
        c.fill_rrect(wr, 4.0, TRACK);
        if p.clip.is_some() {
            let bins = 140;
            let o = self.outline(self.sel, bins);
            let step = wr.w / bins as f32;
            for (i, v) in o.iter().enumerate() {
                let h = (v.min(1.0) * 24.0).max(0.5);
                let x = wr.x + i as f32 * step;
                let inside = (i as f32 / bins as f32) >= p.start && (i as f32 / bins as f32) <= p.end;
                c.line(x, wr.cy() - h, x, wr.cy() + h, 1.0, if inside { WAVE } else { FAINT });
            }
            for v in [p.start, p.end] {
                c.line(wr.x + v * wr.w, wr.y, wr.x + v * wr.w, wr.bottom(), 1.5, ACCENT);
            }
        } else {
            c.text_center(small, wr, FAINT, "no sound: double-click the pad or press Load");
        }
        let by = GRID_Y + 86.0;
        self.chip(c, Rect::new(SIDE_X, by, 70.0, ROW), "Load…", None, Act::Load);
        self.chip(c, Rect::new(SIDE_X + 78.0, by, 70.0, ROW), "Clear", None, Act::Clear);
        let ids = pad_ids()[self.sel];
        let step = KNOB + 12.0;
        let k0 = by + 30.0;
        self.param_knob(c, SIDE_X, k0, "Volume", ids[0]);
        self.param_knob(c, SIDE_X + step, k0, "Pan", ids[1]);
        self.param_knob(c, SIDE_X + step * 2.0, k0, "Pitch", ids[2]);
        let row = |me: &mut DrumUi, c: &mut Canvas, y: f32, fields: &[Field], from: usize| {
            for (i, f) in fields.iter().enumerate() {
                let (n, t) = field_get(&p, *f);
                me.knob(c, SIDE_X + step * (i + from) as f32, y, field_label(*f), n, &t, Act::Knob(*f));
            }
        };
        row(self, c, k0, &[Field::Start, Field::End], 3);
        let k1 = k0 + 62.0;
        row(self, c, k1, &[Field::FadeIn, Field::FadeOut, Field::Attack, Field::Decay, Field::Sustain], 0);
        let k2 = k1 + 62.0;
        row(self, c, k2, &[Field::Release, Field::Cutoff, Field::Reso], 0);
        let cy = k2 + 66.0;
        let half = (SIDE_W - 8.0) / 2.0;
        let rows = [
            [Pick::Filter, Pick::Repeat],
            [Pick::Group, Pick::CutBy],
            [Pick::Out, Pick::Reverse],
            [Pick::Gate, Pick::CutSelf],
        ];
        for (j, pair) in rows.iter().enumerate() {
            for (i, k) in pair.iter().enumerate() {
                let r = Rect::new(SIDE_X + i as f32 * (half + 8.0), cy + j as f32 * (ROW + 6.0), half, ROW);
                self.chip(c, r, &pick_text(&p, *k), pick_on(&p, *k), Act::Pick(*k));
            }
        }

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
        c.text_clip(small, area.x + 12.0, area.y + 10.0, area.w - 120.0, TEXT, &format!("Sound for pad {}:  {dir}", self.sel + 1));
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
            c.text(small, list.x + 12.0, list.y + 10.0, FAINT, "no sounds or folders here");
        }
        c.pop_clip();
    }

    // ----- the browser

    fn open_browser(&mut self) {
        let from = Path::new(&self.kit.pads[self.sel].path).parent().filter(|d| d.is_dir()).map(Path::to_path_buf);
        let last = last_dir().lock().ok().and_then(|d| d.clone());
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let dir = from.or(last).or(home).unwrap_or_else(|| PathBuf::from("/"));
        self.go(dir);
    }

    fn go(&mut self, dir: PathBuf) {
        if let Ok(mut l) = last_dir().lock() {
            *l = Some(dir.clone());
        }
        let entries = list_dir(&dir);
        self.browser = Some(Browser { dir, entries, scroll: 0.0 });
    }

    fn choose(&mut self, i: usize) {
        let Some(b) = &self.browser else { return };
        let Some((name, is_dir)) = b.entries.get(i).cloned() else { return };
        let path = b.dir.join(&name);
        if is_dir {
            self.go(path);
            return;
        }
        match self.shared.load_pad(self.sel, &path.to_string_lossy()) {
            Ok(()) => {
                self.note = format!("loaded {name}");
                self.browser = None;
                self.kit = self.shared.snapshot();
                self.shared.press(self.sel);
                self.shared.release(self.sel);
            }
            Err(e) => self.note = e,
        }
    }

    // ----- events

    fn down(&mut self, x: f32, y: f32, right: bool, dbl: bool, _shift: bool) -> bool {
        self.mouse = (x, y);
        let Some(a) = self.at(x, y) else { return false };
        match a {
            Act::Param(_) => self.logic.down(x, y, right, dbl && !right),
            Act::Pad(n) => {
                self.sel = n;
                if dbl && !right {
                    self.open_browser();
                } else if !right && self.browser.is_none() {
                    self.shared.press(n);
                    self.drag = Drag::Pad(n);
                }
                true
            }
            Act::Knob(f) => {
                if dbl {
                    self.edit(|p| field_set(p, f, default_field(f)));
                } else {
                    let n0 = field_get(&self.kit.pads[self.sel], f).0;
                    self.drag = Drag::Knob { field: f, y0: y, n0 };
                }
                true
            }
            Act::Pick(k) => {
                self.edit(|p| pick_step(p, k, right));
                true
            }
            Act::Load => {
                self.open_browser();
                true
            }
            Act::Clear => {
                self.edit(|p| *p = Pad { volume: p.volume, pan: p.pan, pitch: p.pitch, ..Pad::default() });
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
        self.mouse = (x, y);
        if self.logic.dragging() {
            return self.logic.moved(x, y, shift);
        }
        if let Drag::Knob { field, y0, n0 } = self.drag {
            self.edit(|p| field_set(p, field, dragged(n0, y0 - y, shift)));
            return true;
        }
        let now = self.at(x, y);
        std::mem::replace(&mut self.hover, now) != now
    }

    fn up(&mut self) -> bool {
        let changed = self.logic.up();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Pad(n) => {
                self.shared.release(n);
                true
            }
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
            Some(Act::Knob(f)) => {
                let n = field_get(&self.kit.pads[self.sel], f).0;
                let d = notches * if shift { 0.002 } else { 0.02 };
                self.edit(|p| field_set(p, f, n + d));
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
            Event::Down { x, y, right, dbl, shift } => self.down(x, y, right, dbl, shift),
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
        true
    }
}

/// The editor of an Eros DrumPad instance.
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
        ui.down(r.cx(), r.cy(), false, false, false);
        ui.up();
        redraw(ui);
    }

    fn wav(dir: &Path, name: &str) {
        let x: Vec<f32> = (0..9600).flat_map(|i| { let v = (i as f32 * 0.05).sin() * 0.5; [v, v] }).collect();
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(dir.join(name)).unwrap(), 48000, &x).unwrap();
    }

    #[test]
    fn every_host_parameter_has_a_control_once_its_pad_is_selected() {
        let mut ui = ui();
        let ids = pad_ids();
        assert_eq!(ids.len(), PADS);
        let all: std::collections::HashSet<&str> = DrumParams::default().param_map().into_iter().map(|(id, _, _)| Box::leak(id.into_boxed_str()) as &str).collect();
        for n in 0..PADS {
            for id in ids[n] {
                assert!(all.contains(id), "pad {n}: no parameter {id:?}");
            }
            ui.sel = n;
            redraw(&mut ui);
            for id in ids[n] {
                assert!(ui.hits.iter().any(|(_, a)| matches!(a, Act::Param(p) if p == &id)), "no control for {id}");
            }
        }
        assert!(ui.hits.iter().any(|(_, a)| matches!(a, Act::Param("gain"))));
        assert!(ui.hits.iter().all(|(r, _)| r.x >= 0.0 && r.y >= 0.0 && r.right() <= W as f32 && r.bottom() <= H as f32), "a control leaves the window");
    }

    #[test]
    fn a_pad_plays_while_it_is_held_and_is_selected() {
        let mut ui = ui();
        let r = pad_rect(5);
        ui.down(r.cx(), r.cy(), false, false, false);
        assert_eq!(ui.sel, 5);
        assert_eq!(ui.shared.pads_on.load(Ordering::Relaxed), 1 << 5);
        ui.up();
        assert_eq!(ui.shared.pads_off.load(Ordering::Relaxed), 1 << 5);
        // Pad 1 is at the bottom left, pad 16 at the top right.
        assert!(pad_rect(0).y > pad_rect(12).y && pad_rect(0).x < pad_rect(3).x);
    }

    #[test]
    fn knobs_chips_and_switches_edit_the_kit() {
        let mut ui = ui();
        ui.sel = 2;
        redraw(&mut ui);
        let r = find(&ui, |a| matches!(a, Act::Knob(Field::Start)));
        ui.down(r.cx(), r.cy(), false, false, false);
        ui.moved(r.cx(), r.cy() - 60.0, false);
        ui.up();
        assert!(ui.shared.snapshot().pads[2].start > 0.2, "dragging up raises the start");
        // Double click resets it.
        ui.down(r.cx(), r.cy(), false, true, false);
        ui.up();
        assert_eq!(ui.shared.snapshot().pads[2].start, 0.0);
        redraw(&mut ui);
        click_on(&mut ui, |a| matches!(a, Act::Pick(Pick::Filter)));
        click_on(&mut ui, |a| matches!(a, Act::Pick(Pick::Reverse)));
        click_on(&mut ui, |a| matches!(a, Act::Pick(Pick::Group)));
        let r = find(&ui, |a| matches!(a, Act::Pick(Pick::Repeat)));
        ui.down(r.cx(), r.cy(), true, false, false);
        ui.up();
        let p = ui.shared.snapshot().pads[2].clone();
        assert_eq!((p.filter, p.reverse, p.group, p.repeat), (FilterKind::Lp, true, 1, Repeat::T16));
        // Only that pad changed.
        assert_eq!(ui.shared.snapshot().pads[3], Pad::default());
        // The edit reaches the audio thread's copy and the saved text.
        assert!(ui.shared.text.read().unwrap().contains("pad 3 reverse = true"));
    }

    #[test]
    fn the_file_list_loads_a_sound_into_the_selected_pad() {
        let d = std::env::temp_dir().join(format!("eros-drumpad-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("808s")).unwrap();
        wav(&d, "kick.wav");
        wav(&d.join("808s"), "boom.wav");
        std::fs::write(d.join("notes.txt"), "x").unwrap();
        let mut ui = ui();
        ui.sel = 7;
        ui.go(d.clone());
        redraw(&mut ui);
        let shown: Vec<_> = ui.browser.as_ref().unwrap().entries.iter().map(|(n, d)| (n.as_str(), *d)).collect();
        assert_eq!(shown, vec![("808s", true), ("kick.wav", false)], "folders first, only sounds");
        click_on(&mut ui, |a| matches!(a, Act::Entry(0)));
        assert!(ui.browser.as_ref().unwrap().dir.ends_with("808s"));
        click_on(&mut ui, |a| matches!(a, Act::Up));
        assert!(!ui.browser.as_ref().unwrap().dir.ends_with("808s"));
        click_on(&mut ui, |a| matches!(a, Act::Entry(1)));
        assert!(ui.browser.is_none());
        let p = ui.shared.snapshot().pads[7].clone();
        assert_eq!(p.name, "kick");
        assert_eq!(p.clip.as_ref().map(|c| c.frames()), Some(9600));
        // The pad shows its sound and Clear takes it away again.
        redraw(&mut ui);
        click_on(&mut ui, |a| matches!(a, Act::Clear));
        assert!(ui.shared.snapshot().pads[7].clip.is_none());
        // A bad file says so and keeps the list open.
        std::fs::write(d.join("bad.wav"), "not audio").unwrap();
        ui.go(d.clone());
        let i = ui.browser.as_ref().unwrap().entries.iter().position(|(n, _)| n == "bad.wav").unwrap();
        ui.choose(i);
        assert!(ui.browser.is_some() && !ui.note.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_picture_can_be_dumped() {
        let mut ui = ui();
        let d = std::env::temp_dir().join(format!("eros-drumpad-pic-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        wav(&d, "kick.wav");
        for n in [0usize, 1, 4] {
            ui.shared.load_pad(n, &d.join("kick.wav").to_string_lossy()).unwrap();
        }
        ui.shared.edit(|k| k.pads[0].reverse = true);
        redraw(&mut ui);
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        ui.draw(&mut c);
        let mut px = vec![0u32; (W * H) as usize];
        c.copy_to_xrgb(&mut px);
        let colors: std::collections::HashSet<u32> = px.iter().copied().collect();
        assert!(colors.len() > 20);
        if let Some(path) = std::env::var_os("EROS_DRUMPAD_PICTURE") {
            let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
            std::fs::write(path, bytes).unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
