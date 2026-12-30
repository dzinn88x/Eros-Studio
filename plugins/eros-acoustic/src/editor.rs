// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Acoustic's editor: the strings vibrating (drawn from each string's real level and pitch), the body's response, the knobs of the
//! patch (Decay, Bright, Stiffness, Pick pos, Hardness, Pick noise, Fret noise, Strum, Body size, Wood, Mic, Ambience, Body, Spread),
//! the host's offsets, the instrument, body and articulation, and a browser of patches by category (the ones that come with it and
//! the `.eacoustic` files in the user's folder). "Hear note" and "Hear chord" play the sound through the plugin.
//! Drag a knob up or down (Shift: fine), double-click to reset.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use nice_plug::context::gui::GuiContext;
use os_dsp::acoustic::{self as ac, body_curve, BodyKind, Instrument, Patch, INFO};
use os_panel::app::{App, AppEditor, Event};
use os_panel::{dragged, Hit, Logic};
use os_theme::Color;
use os_ui::{Canvas, Font, Rect};

use crate::{AcousticParams, Shared};

pub const W: u32 = 880;
pub const H: u32 = 540;

const BG: Color = Color::rgb(0x1a1714);
const PANEL: Color = Color::rgb(0x25201c);
const CARD: Color = Color::rgb(0x302a24);
const EDGE: Color = Color::rgb(0x4a4137);
const TEXT: Color = Color::rgb(0xe6dccd);
const DIM: Color = Color::rgb(0x9a8f80);
const FAINT: Color = Color::rgb(0x6a6054);
const TRACK: Color = Color::rgb(0x15120f);
const ACCENT: Color = Color::rgb(0xd9a05b);
const STRING: Color = Color::rgb(0xe8d9b0);
const ROW: f32 = 22.0;
const KNOB: f32 = 46.0;

/// The patch's knobs in the two rows (the strum direction is a chip); the struck instruments have no strum or fret.
const ROW1: [usize; 7] = [ac::DECAY, ac::BRIGHT, ac::STIFF, ac::PICK, ac::HARD, ac::NOISE, ac::FRET];
const ROW2: [usize; 7] = [ac::STRUM, ac::SIZE, ac::WOOD, ac::MIC, ac::AMB, ac::BODYMIX, ac::SPREAD];
const ROW1_STRUCK: [usize; 7] = [ac::DECAY, ac::BRIGHT, ac::STIFF, ac::PICK, ac::HARD, ac::NOISE, ac::UNISON];
const ROW2_STRUCK: [usize; 7] = [ac::SYMP, ac::SIZE, ac::WOOD, ac::MIC, ac::AMB, ac::BODYMIX, ac::SPREAD];

const ROW1_BOWED: [usize; 7] = [ac::DECAY, ac::BRIGHT, ac::PICK, ac::HARD, ac::NOISE, ac::STRUM, ac::UNISON];
const ROW2_BOWED: [usize; 7] = [ac::SYMP, ac::SIZE, ac::WOOD, ac::MIC, ac::AMB, ac::BODYMIX, ac::SPREAD];

/// The two rows of knobs of an instrument.
fn rows_of(inst: Instrument) -> [[usize; 7]; 2] {
    if inst.bowed() || inst.wind() {
        [ROW1_BOWED, ROW2_BOWED]
    } else if inst.struck() {
        [ROW1_STRUCK, ROW2_STRUCK]
    } else {
        [ROW1, ROW2]
    }
}

/// What a knob is called for an instrument.
fn label_of(inst: Instrument, i: usize) -> &'static str {
    if inst.wind() {
        return match i {
            ac::DECAY => "Release",
            ac::PICK => "Embouchure",
            ac::HARD => "Reed / lip",
            ac::NOISE => "Breath",
            ac::STRUM => "Attack",
            ac::UNISON => "Vib depth",
            ac::SYMP => "Vib rate",
            _ => INFO[i].label,
        };
    }
    if inst.bowed() {
        return match i {
            ac::DECAY => "Release",
            ac::PICK => "Bow pos",
            ac::HARD => "Pressure",
            ac::NOISE => "Bow noise",
            ac::STRUM => "Attack",
            ac::UNISON => "Vib depth",
            ac::SYMP => "Vib rate",
            _ => INFO[i].label,
        };
    }
    if !inst.struck() {
        return INFO[i].label;
    }
    match i {
        ac::PICK => "Strike pos",
        ac::HARD => "Hammer",
        ac::NOISE => "Key noise",
        ac::STIFF if inst.modal() => "Stiffness",
        _ => INFO[i].label,
    }
}
const HOST: [(&str, &str); 8] = [
    ("pick", "Pick pos"),
    ("size", "Body size"),
    ("fret", "Fret noise"),
    ("strum", "Strum"),
    ("bright", "Bright"),
    ("decay", "Decay"),
    ("mic", "Mic"),
    ("amb", "Ambience"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Param(&'static str),
    Knob(usize),
    Instrument,
    Body,
    Dir,
    Files,
    Save,
    HearNote,
    HearChord,
    Entry(usize),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    Knob { idx: usize, y0: f32, n0: f32 },
}

#[derive(Clone, Debug)]
enum Entry {
    Header,
    Factory(usize),
    File(PathBuf),
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Where the user's patches are saved and listed.
pub fn patches_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".local/share"))).unwrap_or_else(|| PathBuf::from("."));
    base.join("eros-studio").join("acoustic")
}

fn factory() -> &'static Vec<Patch> {
    static F: OnceLock<Vec<Patch>> = OnceLock::new();
    F.get_or_init(ac::factory)
}

fn norm_of(i: usize, v: f32) -> f32 {
    ((v - INFO[i].min) / (INFO[i].max - INFO[i].min)).clamp(0.0, 1.0)
}

fn from_norm(i: usize, n: f32) -> f32 {
    INFO[i].min + (INFO[i].max - INFO[i].min) * n.clamp(0.0, 1.0)
}

fn value_text(inst: Instrument, i: usize, v: f32) -> String {
    if (inst.bowed() || inst.wind()) && i == ac::UNISON {
        return format!("{:.0} ct", v * 30.0);
    }
    if (inst.bowed() || inst.wind()) && i == ac::SYMP {
        return format!("{:.1} Hz", 3.5 + 3.5 * v);
    }
    match i {
        ac::STRUM => format!("{v:.0} ms"),
        ac::PICK => format!("{:.0} %", v * 100.0),
        ac::UNISON => format!("{:.1} ct", v * 4.0),
        ac::SIZE => format!("{v:+.2}"),
        _ => format!("{:.0} %", v * 100.0),
    }
}

fn last_dir() -> &'static Mutex<Option<PathBuf>> {
    static D: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(None))
}

struct Browser {
    entries: Vec<(String, Entry)>,
    scroll: f32,
}

pub struct AcousticUi {
    _params: Arc<AcousticParams>,
    shared: Arc<Shared>,
    logic: Logic,
    patch: Patch,
    hits: Vec<(Rect, Act)>,
    drag: Drag,
    hover: Option<Act>,
    browser: Option<Browser>,
    note: String,
    out_dir: Option<PathBuf>,
    t0: Instant,
}

impl AcousticUi {
    pub fn new(params: Arc<AcousticParams>, shared: Arc<Shared>, ctx: Option<GuiContext>) -> AcousticUi {
        let logic = Logic::new(&*params, ctx);
        AcousticUi { patch: shared.patch(), _params: params, shared, logic, hits: Vec::new(), drag: Drag::None, hover: None, browser: None, note: String::new(), out_dir: None, t0: Instant::now() }
    }

    fn at(&self, x: f32, y: f32) -> Option<Act> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    fn edit(&mut self, f: impl FnOnce(&mut Patch)) {
        self.shared.edit(f);
        self.patch = self.shared.patch();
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
            self.patch = self.shared.patch();
        }
        c.clear(BG);
        let (big, small, mid) = (Font::new(15), Font::new(10), Font::new(12));
        c.fill_rect(Rect::new(0.0, 0.0, W as f32, 58.0), PANEL);
        c.text(big, 14.0, 15.0, TEXT, "Eros Acoustic");
        c.text_clip(mid, 130.0, 18.0, 150.0, DIM, &self.patch.name);
        self.chip(c, Rect::new(290.0, 16.0, 70.0, ROW), "Patches", None, Act::Files);
        self.chip(c, Rect::new(366.0, 16.0, 80.0, ROW), "Save patch", None, Act::Save);
        self.chip(c, Rect::new(452.0, 16.0, 84.0, ROW), "Hear note", None, Act::HearNote);
        self.chip(c, Rect::new(542.0, 16.0, 90.0, ROW), "Hear chord", None, Act::HearChord);
        self.param_knob(c, W as f32 - 76.0, 0.0, "Master", "gain");
        if !self.note.is_empty() {
            let note = self.note.clone();
            c.text_right(small, W as f32 - 90.0, 36.0, DIM, &note);
        }

        // the strings
        let area = Rect::new(14.0, 68.0, 556.0, 176.0);
        c.fill_rrect(area, 6.0, TRACK);
        self.draw_strings(c, area);
        // the body
        let body = Rect::new(584.0, 68.0, 282.0, 176.0);
        c.fill_rrect(body, 6.0, TRACK);
        c.text(small, body.x + 8.0, body.y + 6.0, FAINT, &format!("Body: {}", self.patch.body.name()));
        let curve = body_curve(&self.patch, 120);
        let step = (body.w - 16.0) / (curve.len() - 1) as f32;
        let base = body.bottom() - 14.0;
        for (i, v) in curve.iter().enumerate().skip(1) {
            let (x0, x1) = (body.x + 8.0 + (i - 1) as f32 * step, body.x + 8.0 + i as f32 * step);
            c.line(x0, base - curve[i - 1] * 128.0, x1, base - v * 128.0, 1.5, ACCENT);
        }
        c.text(small, body.x + 8.0, body.bottom() - 12.0, FAINT, "50 Hz");
        c.text_right(small, body.right() - 8.0, body.bottom() - 12.0, FAINT, "8 kHz");

        // the choices
        let p = self.patch.clone();
        self.chip(c, Rect::new(14.0, 254.0, 190.0, ROW), &format!("Instrument: {}", p.instrument.name()), None, Act::Instrument);
        self.chip(c, Rect::new(210.0, 254.0, 190.0, ROW), &format!("Body: {}", p.body.name()), None, Act::Body);
        let struck = p.instrument.struck();
        if p.instrument.wind() {
            let mode = if p.v[ac::DIR] >= 0.5 { "Legato" } else { "Poly" };
            self.chip(c, Rect::new(406.0, 254.0, 150.0, ROW), &format!("Mode: {mode}"), None, Act::Dir);
            c.text(small, 566.0, 259.0, FAINT, "Mod wheel: vibrato   Aftertouch: breath");
        } else if p.instrument.bowed() {
            let mode = if p.v[ac::DIR] >= 0.5 { "Legato" } else { "Poly" };
            self.chip(c, Rect::new(406.0, 254.0, 150.0, ROW), &format!("Mode: {mode}"), None, Act::Dir);
            c.text(small, 566.0, 259.0, FAINT, "Mod wheel: vibrato   Aftertouch: pressure");
        } else if struck {
            c.text(small, 412.0, 259.0, FAINT, "Pedal (CC 64) lifts the dampers");
        } else {
            let dir = ["Alternate", "Down", "Up"][(p.v[ac::DIR].round() as usize).min(2)];
            self.chip(c, Rect::new(406.0, 254.0, 150.0, ROW), &format!("Strum: {dir}"), None, Act::Dir);
            if let Some(s) = self.logic.vals.shown("artic") {
                let r = Rect::new(562.0, 254.0, 150.0, ROW);
                let text = format!("Art: {}", s.text);
                self.chip(c, r, &text, Some(s.norm > 0.0), Act::Param("artic"));
            }
            c.text(small, 720.0, 258.0, FAINT, &format!("now: {}", self.shared.art().name()));
        }

        // the patch's knobs
        let step = KNOB + 22.0;
        c.text(small, 14.0, 288.0, FAINT, "Patch");
        let rows = rows_of(p.instrument);
        for (row, list) in rows.iter().enumerate() {
            for (j, idx) in list.iter().enumerate() {
                let v = p.v[*idx];
                self.knob(c, 14.0 + step * j as f32, 304.0 + 74.0 * row as f32, label_of(p.instrument, *idx), norm_of(*idx, v), &value_text(p.instrument, *idx, v), Act::Knob(*idx));
            }
        }
        // the host's offsets
        c.fill_rrect(Rect::new(560.0, 284.0, 306.0, 232.0), 8.0, PANEL);
        c.text(small, 572.0, 292.0, FAINT, "Host offsets (automatable)");
        for (j, (id, label)) in HOST.iter().enumerate() {
            let (col, row) = (j % 4, j / 4);
            self.param_knob(c, 572.0 + 74.0 * col as f32, 312.0 + 84.0 * row as f32, label, id);
        }
        if p.instrument.wind() {
            c.text(small, 14.0, 460.0, FAINT, "Winds and brass: the note lasts as long as the key; velocity is the breath, the mod wheel adds vibrato, aftertouch blows harder.");
            c.text(small, 14.0, 476.0, FAINT, "Legato mode: an overlapping note changes pitch in the same breath; Poly mode: every note has its own breath.");
        } else if p.instrument.bowed() {
            c.text(small, 14.0, 460.0, FAINT, "Bowed instruments: the note lasts as long as the key; velocity is the bow's speed, the mod wheel adds vibrato, aftertouch presses the bow.");
            c.text(small, 14.0, 476.0, FAINT, "Legato mode: an overlapping note slides on the same bow; Poly mode: every note has its own string.");
        } else if struck {
            c.text(small, 14.0, 460.0, FAINT, "Struck instruments: every note is a hammer or mallet blow; the pedal keeps the keys ringing and lets the strings answer each other.");
        } else {
            c.text(small, 14.0, 460.0, FAINT, "MIDI: notes 12-16 are keyswitches (Normal, Palm mute, Harmonic, Slide, Legato); chords are strummed on the real strings; pedal = sustain.");
            c.text(small, 14.0, 476.0, FAINT, "Legato / Slide: an overlapping note on the same string becomes a hammer-on, pull-off or slide.");
        }

        if self.browser.is_some() {
            self.draw_browser(c);
        }
        self.logic.hits = self
            .hits
            .iter()
            .filter_map(|(r, a)| match a {
                Act::Param(id) => Some(Hit { id, r: *r, stepped: *id == "artic" }),
                _ => None,
            })
            .collect();
    }

    fn draw_strings(&mut self, c: &mut Canvas, area: Rect) {
        let n = if self.patch.instrument.struck() { ac::PVOICES } else { self.shared.string_count().max(self.patch.instrument.voices()).max(1) };
        let shown = n.min(ac::MAX_STRINGS);
        let t = self.t0.elapsed().as_secs_f32();
        let lane = (area.h - 12.0) / shown as f32;
        for i in 0..shown {
            let (amp, hz) = self.shared.string(i);
            let y = area.y + 6.0 + lane * (i as f32 + 0.5);
            // thinner strings are higher
            let thick = if self.patch.instrument.fretted() { 2.2 - 1.6 * (i as f32 / shown as f32) } else { 1.0 };
            c.line(area.x + 10.0, y, area.right() - 10.0, y, thick.max(0.6), EDGE);
            let a = (amp * 90.0).clamp(0.0, 1.0) * lane * 0.45;
            if a > 0.3 && hz > 0.0 {
                // a standing wave: the fundamental and the second partial, moving at a pace that follows the pitch (slowed to be seen)
                let w = area.w - 20.0;
                let mut prev = (area.x + 10.0, y);
                let phase = t * (hz * 0.04).min(60.0);
                for k in 1..=80 {
                    let x = k as f32 / 80.0;
                    let off = a * ((std::f32::consts::PI * x).sin() * (phase * std::f32::consts::TAU).cos() + 0.35 * (std::f32::consts::TAU * x).sin() * (phase * 2.0 * std::f32::consts::TAU).cos());
                    let p = (area.x + 10.0 + w * x, y + off);
                    c.line(prev.0, prev.1, p.0, p.1, thick.max(1.0), STRING);
                    prev = p;
                }
            }
            if hz > 0.0 && amp > 0.0 {
                c.text_right(Font::new(9), area.right() - 8.0, y - 10.0, DIM, &format!("{hz:.0} Hz"));
            }
        }
    }

    fn draw_browser(&mut self, c: &mut Canvas) {
        let area = Rect::new(14.0, 68.0, 852.0, 448.0);
        c.fill_rrect(area, 8.0, PANEL);
        c.stroke_rrect(area, 8.0, 1.0, ACCENT);
        let Some(b) = &self.browser else { return };
        let (entries, scroll) = (b.entries.clone(), b.scroll);
        let small = Font::new(11);
        c.text(small, area.x + 12.0, area.y + 10.0, TEXT, &format!("Patches by category   (your .eacoustic files: {})", patches_dir().display()));
        self.chip(c, Rect::new(area.right() - 86.0, area.y + 6.0, 74.0, ROW), "Close", None, Act::Close);
        let list = Rect::new(area.x + 12.0, area.y + 40.0, area.w - 24.0, area.h - 52.0);
        c.fill_rrect(list, 4.0, TRACK);
        c.push_clip(list);
        for (i, (label, entry)) in entries.iter().enumerate() {
            let y = list.y + 4.0 + i as f32 * 20.0 - scroll;
            if y + 20.0 < list.y || y > list.bottom() {
                continue;
            }
            let r = Rect::new(list.x + 4.0, y, list.w - 8.0, 19.0);
            if matches!(entry, Entry::Header) {
                c.text(small, r.x + 8.0, y + 3.0, ACCENT, label);
                continue;
            }
            let act = Act::Entry(i);
            if self.hover == Some(act) {
                c.fill_rrect(r, 3.0, EDGE);
            }
            c.text_clip(small, r.x + 24.0, y + 3.0, r.w - 32.0, TEXT, label);
            self.hits.push((r.intersect(&list), act));
        }
        c.pop_clip();
    }

    // ----- actions

    fn out_dir(&self) -> PathBuf {
        self.out_dir.clone().unwrap_or_else(patches_dir)
    }

    fn open_browser(&mut self) {
        let mut entries: Vec<(String, Entry)> = Vec::new();
        let f = factory();
        let mut cats: Vec<String> = Vec::new();
        for p in f {
            if !cats.contains(&p.category) {
                cats.push(p.category.clone());
            }
        }
        for cat in cats {
            entries.push((cat.clone(), Entry::Header));
            for (i, p) in f.iter().enumerate().filter(|(_, p)| p.category == cat) {
                entries.push((p.name.clone(), Entry::Factory(i)));
            }
        }
        let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(self.out_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("eacoustic"))
            .map(|e| (e.path().file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), e.path()))
            .collect();
        files.sort();
        if !files.is_empty() {
            entries.push(("User".into(), Entry::Header));
            for (name, path) in files {
                entries.push((name, Entry::File(path)));
            }
        }
        if let Ok(mut l) = last_dir().lock() {
            *l = Some(self.out_dir());
        }
        self.browser = Some(Browser { entries, scroll: 0.0 });
    }

    fn choose(&mut self, i: usize) {
        let Some(b) = &self.browser else { return };
        let Some((name, entry)) = b.entries.get(i).cloned() else { return };
        let patch = match entry {
            Entry::Header => return,
            Entry::Factory(k) => factory().get(k).cloned(),
            Entry::File(path) => match std::fs::read_to_string(&path) {
                Ok(t) => Some(Patch::from_text(&t).0),
                Err(e) => {
                    self.note = e.to_string();
                    None
                }
            },
        };
        if let Some(p) = patch {
            self.shared.set_patch(p);
            self.patch = self.shared.patch();
            self.note = format!("patch: {name}");
            self.browser = None;
            self.shared.audition(true);
        }
    }

    fn save(&mut self) {
        let dir = self.out_dir();
        let _ = std::fs::create_dir_all(&dir);
        let clean: String = self.patch.name.chars().map(|ch| if ch.is_alphanumeric() || " -_".contains(ch) { ch } else { '_' }).collect();
        let clean = if clean.is_empty() { "patch".to_string() } else { clean };
        let mut path = dir.join(format!("{clean}.eacoustic"));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{clean} {n}.eacoustic"));
            n += 1;
        }
        let mut p = self.patch.clone();
        if p.category == "Guitars" && p.instrument != Instrument::Nylon && p.instrument != Instrument::Steel && p.instrument != Instrument::Clean {
            p.category = "User".into();
        }
        self.note = match std::fs::write(&path, p.to_text()) {
            Ok(()) => format!("saved {}", path.display()),
            Err(e) => format!("could not save: {e}"),
        };
    }

    // ----- events

    fn down(&mut self, x: f32, y: f32, right: bool, dbl: bool) -> bool {
        let Some(a) = self.at(x, y) else { return false };
        match a {
            Act::Param(_) => self.logic.down(x, y, right, dbl && !right),
            Act::Knob(i) => {
                if dbl {
                    let d = Patch::new(self.patch.instrument).v[i];
                    self.edit(|p| p.v[i] = d);
                } else {
                    self.drag = Drag::Knob { idx: i, y0: y, n0: norm_of(i, self.patch.v[i]) };
                }
                true
            }
            Act::Instrument => {
                let all = Instrument::ALL;
                let i = all.iter().position(|k| *k == self.patch.instrument).unwrap_or(0);
                let next = all[(i + if right { all.len() - 1 } else { 1 }) % all.len()];
                // a new instrument starts from its own sound
                self.edit(|p| {
                    let mut np = Patch::new(next);
                    np.name = format!("{} (edited)", next.name());
                    np.category = p.category.clone();
                    *p = np;
                });
                self.shared.audition(true);
                true
            }
            Act::Body => {
                let all = BodyKind::ALL;
                let i = all.iter().position(|k| *k == self.patch.body).unwrap_or(0);
                let next = all[(i + if right { all.len() - 1 } else { 1 }) % all.len()];
                self.edit(|p| p.body = next);
                true
            }
            Act::Dir => {
                if self.patch.instrument.bowed() || self.patch.instrument.wind() {
                    self.edit(|p| p.v[ac::DIR] = if p.v[ac::DIR] >= 0.5 { 0.0 } else { 1.0 });
                } else {
                    self.edit(|p| p.v[ac::DIR] = (p.v[ac::DIR].round() + if right { 2.0 } else { 1.0 }) % 3.0);
                }
                true
            }
            Act::Files => {
                self.open_browser();
                true
            }
            Act::Save => {
                self.save();
                true
            }
            Act::HearNote => {
                self.shared.audition(false);
                true
            }
            Act::HearChord => {
                self.shared.audition(true);
                true
            }
            Act::Entry(i) => {
                self.choose(i);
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
            let max = (b.entries.len() as f32 * 20.0 - 380.0).max(0.0);
            b.scroll = (b.scroll - notches * 40.0).clamp(0.0, max);
            return true;
        }
        match self.at(x, y) {
            Some(Act::Param(_)) => self.logic.wheel(x, y, notches, shift),
            Some(Act::Knob(i)) => {
                let v = from_norm(i, norm_of(i, self.patch.v[i]) + notches * if shift { 0.002 } else { 0.02 });
                self.edit(|p| p.v[i] = v);
                true
            }
            _ => false,
        }
    }
}

impl App for AcousticUi {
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
        true
    }
}

/// The editor of an Eros Acoustic instance.
pub fn new(params: Arc<AcousticParams>, shared: Arc<Shared>) -> AppEditor {
    AppEditor::new((W, H), Arc::new(move |ctx| Box::new(AcousticUi::new(params.clone(), shared.clone(), Some(ctx)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nice_plug::prelude::Params;
    use std::sync::RwLock;

    fn ui() -> AcousticUi {
        let params = Arc::new(AcousticParams::default());
        let shared = Arc::new(Shared::new(Arc::new(RwLock::new(String::new()))));
        let mut ui = AcousticUi::new(params, shared, None);
        redraw(&mut ui);
        ui
    }

    fn redraw(ui: &mut AcousticUi) {
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        ui.draw(&mut c);
        if let Some(path) = std::env::var_os("EROS_ACOUSTIC_PICTURE") {
            let mut px = vec![0u32; (W * H) as usize];
            c.copy_to_xrgb(&mut px);
            let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
            let _ = std::fs::write(path, bytes);
        }
    }

    fn find(ui: &AcousticUi, f: impl Fn(&Act) -> bool) -> Rect {
        ui.hits.iter().find(|(_, a)| f(a)).unwrap_or_else(|| panic!("no such control")).0
    }

    fn click_on(ui: &mut AcousticUi, f: impl Fn(&Act) -> bool) {
        let r = find(ui, f);
        ui.down(r.cx(), r.cy(), false, false);
        ui.up();
        redraw(ui);
    }

    #[test]
    fn every_control_is_inside_the_window_and_every_host_control_exists() {
        let ui = ui();
        let all: std::collections::HashSet<String> = AcousticParams::default().param_map().into_iter().map(|(id, _, _)| id).collect();
        for (r, a) in &ui.hits {
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= W as f32 && r.bottom() <= H as f32, "{a:?} {r:?}");
            if let Act::Param(id) = a {
                assert!(all.contains(*id), "{id}");
            }
        }
        assert_eq!(ui.hits.iter().filter(|(_, a)| matches!(a, Act::Param(_))).count(), 8 + 2, "eight offsets, the master and the articulation");
    }

    #[test]
    fn knobs_instrument_body_and_strum_change_the_patch() {
        let mut ui = ui();
        let r = find(&ui, |a| *a == Act::Knob(ac::BRIGHT));
        let before = ui.shared.patch().v[ac::BRIGHT];
        ui.down(r.cx(), r.cy(), false, false);
        ui.moved(r.cx(), r.cy() - 40.0, false);
        ui.up();
        assert!(ui.shared.patch().v[ac::BRIGHT] > before);
        click_on(&mut ui, |a| *a == Act::Instrument);
        assert_eq!(ui.shared.patch().instrument, Instrument::Steel);
        assert_eq!(ui.shared.patch().body, BodyKind::Dreadnought, "a new instrument comes with its own body");
        click_on(&mut ui, |a| *a == Act::Body);
        assert_eq!(ui.shared.patch().body, BodyKind::Classic);
        click_on(&mut ui, |a| *a == Act::Dir);
        assert_eq!(ui.shared.patch().v[ac::DIR], 1.0);
    }

    #[test]
    fn the_browser_lists_the_patches_by_category_and_loads_one() {
        let mut ui = ui();
        let d = std::env::temp_dir().join(format!("eros-acoustic-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        ui.out_dir = Some(d.clone());
        click_on(&mut ui, |a| *a == Act::Save);
        assert!(std::fs::read_dir(&d).unwrap().count() == 1, "{}", ui.note);
        click_on(&mut ui, |a| *a == Act::Files);
        let b = ui.browser.as_ref().unwrap();
        let headers: Vec<&str> = b.entries.iter().filter(|(_, e)| matches!(e, Entry::Header)).map(|(n, _)| n.as_str()).collect();
        assert_eq!(headers, ["Guitars", "Bass", "Harp & Ukulele", "Piano & Keys", "Mallets", "Strings", "Winds & Brass", "User"]);
        let want = b.entries.iter().position(|(n, _)| n == "Harp Concert").unwrap();
        click_on(&mut ui, |a| *a == Act::Entry(want));
        assert!(ui.browser.is_none());
        assert_eq!(ui.shared.patch().instrument, Instrument::Harp);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hearing_asks_the_plugin_to_play() {
        let mut ui = ui();
        click_on(&mut ui, |a| *a == Act::HearChord);
        assert_eq!(ui.shared.audition.load(std::sync::atomic::Ordering::Relaxed), 2);
        click_on(&mut ui, |a| *a == Act::HearNote);
        assert_eq!(ui.shared.audition.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn a_struck_instrument_has_its_own_knobs_and_no_strum() {
        let mut ui = ui();
        ui.shared.set_patch(Patch::new(Instrument::Piano));
        redraw(&mut ui);
        assert!(ui.hits.iter().any(|(_, a)| *a == Act::Knob(ac::UNISON)));
        assert!(ui.hits.iter().any(|(_, a)| *a == Act::Knob(ac::SYMP)));
        assert!(!ui.hits.iter().any(|(_, a)| matches!(a, Act::Dir | Act::Knob(ac::STRUM) | Act::Knob(ac::FRET))));
        for (r, a) in &ui.hits {
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= W as f32 && r.bottom() <= H as f32, "{a:?} {r:?}");
        }
        let r = find(&ui, |a| *a == Act::Knob(ac::HARD));
        let before = ui.shared.patch().v[ac::HARD];
        ui.down(r.cx(), r.cy(), false, false);
        ui.moved(r.cx(), r.cy() - 30.0, false);
        ui.up();
        assert!(ui.shared.patch().v[ac::HARD] > before);
    }

    #[test]
    fn a_bowed_instrument_has_bow_knobs_and_a_legato_mode() {
        let mut ui = ui();
        ui.shared.set_patch(Patch::new(Instrument::Cello));
        redraw(&mut ui);
        for k in [ac::PICK, ac::HARD, ac::STRUM, ac::UNISON, ac::SYMP] {
            assert!(ui.hits.iter().any(|(_, a)| *a == Act::Knob(k)), "{k}");
        }
        assert!(!ui.hits.iter().any(|(_, a)| matches!(a, Act::Knob(ac::FRET) | Act::Knob(ac::STIFF))));
        for (r, a) in &ui.hits {
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= W as f32 && r.bottom() <= H as f32, "{a:?} {r:?}");
        }
        assert_eq!(ui.shared.patch().v[ac::DIR], 1.0);
        click_on(&mut ui, |a| *a == Act::Dir);
        assert_eq!(ui.shared.patch().v[ac::DIR], 0.0);
        assert_eq!(value_text(Instrument::Cello, ac::UNISON, 1.0), "30 ct");
    }

    #[test]
    fn a_wind_instrument_has_breath_knobs_and_a_legato_mode() {
        let mut ui = ui();
        ui.shared.set_patch(Patch::new(Instrument::Clarinet));
        redraw(&mut ui);
        for k in [ac::PICK, ac::HARD, ac::NOISE, ac::STRUM, ac::UNISON, ac::SYMP] {
            assert!(ui.hits.iter().any(|(_, a)| *a == Act::Knob(k)), "{k}");
        }
        assert!(!ui.hits.iter().any(|(_, a)| matches!(a, Act::Knob(ac::FRET) | Act::Knob(ac::STIFF))));
        for (r, a) in &ui.hits {
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= W as f32 && r.bottom() <= H as f32, "{a:?} {r:?}");
        }
        let before = ui.shared.patch().v[ac::DIR];
        click_on(&mut ui, |a| *a == Act::Dir);
        assert_ne!(ui.shared.patch().v[ac::DIR], before);
        assert_eq!(label_of(Instrument::Clarinet, ac::HARD), "Reed / lip");
    }
}
