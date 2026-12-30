// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Chopper's editor: the waveform (scroll the wheel to zoom at the pointer, Shift + wheel to move along it) with
//! draggable markers (start, end, the loop's points, the fades) and the slices as coloured, numbered regions: click a
//! slice to hear it, drag its line to move it, double-click to cut a new one, right-click a line to remove it. Under it
//! the slicing (transients, a tempo grid, equal parts), the re-timing (fit to the host's tempo, pitch without changing
//! the length), the Classic / One-Shot / Slice choice and the knobs. Volume, pan, pitch, cutoff and the master gain are
//! host parameters; the rest edits the setting through [`Shared::edit`]. Drag a knob up or down (Shift: fine),
//! double-click it to reset; click a chip for its next choice (right click: back).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use nice_plug::context::gui::GuiContext;
use os_dsp::chopper::{Chop, Loop, Mode, BASE_NOTE, MAX_SLICES};
use os_dsp::drumpad::FilterKind;
use os_panel::app::{App, AppEditor, Event};
use os_panel::{dragged, Logic};
use os_theme::Color;
use os_ui::{Canvas, Font, Rect};

use crate::{ChopParams, Shared};

pub const W: u32 = 880;
pub const H: u32 = 576;

const BG: Color = Color::rgb(0x16181c);
const PANEL: Color = Color::rgb(0x20242a);
const CARD: Color = Color::rgb(0x282d35);
const EDGE: Color = Color::rgb(0x3a4049);
const TEXT: Color = Color::rgb(0xd9dde3);
const DIM: Color = Color::rgb(0x8b929d);
const FAINT: Color = Color::rgb(0x5d636d);
const TRACK: Color = Color::rgb(0x12141a);
const ACCENT: Color = Color::rgb(0xf0a030);
const WAVE: Color = Color::rgb(0x3fc4b0);
const START: Color = Color::rgb(0x6fd36f);
const END: Color = Color::rgb(0xe8605a);
const LOOP: Color = Color::rgb(0x5aa0f0);
const FADE: Color = Color::rgb(0xc9b3ff);
const SLICE_COLORS: [Color; 8] = [Color::rgb(0xf0a030), Color::rgb(0xe8605a), Color::rgb(0xc86bd8), Color::rgb(0x6f8ff0), Color::rgb(0x3fc4b0), Color::rgb(0x6fd36f), Color::rgb(0xd8d35a), Color::rgb(0xf08a5a)];

const WX: f32 = 14.0;
const WY: f32 = 100.0;
const WW: f32 = 852.0;
const WH: f32 = 190.0;
const KNOB: f32 = 46.0;
const ROW: f32 = 22.0;
/// How near (in pixels) the pointer must be to a marker to take it.
const GRAB: f32 = 5.0;

/// Knobs that edit the setting (the host's controls are the `Act::Param`s).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    Start,
    End,
    FadeIn,
    FadeOut,
    LoopStart,
    LoopEnd,
    Xfade,
    Attack,
    Decay,
    Sustain,
    Release,
    Reso,
    Glide,
    SrcBpm,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Loop,
    Filter,
    Reverse,
    Mono,
    Gate,
    Choke,
    Sync,
}

/// How the sound is cut.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    /// Where the hits start (the rise, in dB, that counts as one).
    Transients(f32),
    /// A grid of this many beats.
    Grid(f32),
    /// This many equal parts.
    Even(usize),
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Retime {
    /// The sound's own tempo from its length.
    Detect,
    /// Stretch (without changing pitch) so that the sound's tempo is the host's.
    Fit,
    /// Shift the pitch by semitones without changing the length.
    Pitch(f64),
    /// Length times this, pitch kept.
    Stretch(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Mode(Mode),
    Param(&'static str),
    Knob(Field),
    Pick(Pick),
    Root(i8),
    Cut(Cut),
    Retime(Retime),
    Wave,
    Files,
    SaveChop,
    Eaudio,
    Midi,
    Entry(usize),
    Up,
    Close,
}

/// What is under a drag in the waveform.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Start,
    End,
    LoopStart,
    LoopEnd,
    FadeIn,
    FadeOut,
    Slice(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    None,
    Knob { field: Field, y0: f32, n0: f32 },
    Marker(Grab),
    /// A key held down by the pointer in the waveform.
    Key(u8),
}

const AUDIO: [&str; 6] = ["wav", "flac", "ogg", "mp3", "aif", "aiff"];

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
            let ext = e.path().extension().and_then(|x| x.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
            let sound = AUDIO.contains(&ext.as_str()) || ext == "eaudio" || ext == "echop";
            (dir || sound).then_some((name, dir))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    v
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

pub struct ChopUi {
    _params: Arc<ChopParams>,
    shared: Arc<Shared>,
    logic: Logic,
    chop: Chop,
    hits: Vec<(Rect, Act)>,
    drag: Drag,
    hover: Option<Act>,
    mouse: (f32, f32),
    browser: Option<Browser>,
    /// The part of the sound shown, as fractions of its length.
    view: (f32, f32),
    /// The waveform's outline for the view and width it was made for.
    peaks: Option<(usize, (u32, u32), usize, Vec<f32>)>,
    note: String,
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn field_get(c: &Chop, f: Field) -> (f32, String) {
    let s = |v: f32| format!("{v:.2} s");
    let pct = |v: f32| format!("{:.0} %", v * 100.0);
    let sq = |v: f32| (v / 2.0).clamp(0.0, 1.0).sqrt();
    match f {
        Field::Start => (c.start, pct(c.start)),
        Field::End => (c.end, pct(c.end)),
        Field::FadeIn => ((c.fade_in / 2.0).clamp(0.0, 1.0), s(c.fade_in)),
        Field::FadeOut => ((c.fade_out / 2.0).clamp(0.0, 1.0), s(c.fade_out)),
        Field::LoopStart => (c.loop_start, pct(c.loop_start)),
        Field::LoopEnd => (c.loop_end, pct(c.loop_end)),
        Field::Xfade => (sq(c.xfade), s(c.xfade)),
        Field::Attack => (sq(c.adsr.attack), s(c.adsr.attack)),
        Field::Decay => (sq(c.adsr.decay), s(c.adsr.decay)),
        Field::Sustain => (c.adsr.sustain, pct(c.adsr.sustain)),
        Field::Release => (sq(c.adsr.release), s(c.adsr.release)),
        Field::Reso => (c.reso, pct(c.reso)),
        Field::Glide => ((c.glide / 2.0).clamp(0.0, 1.0).sqrt(), s(c.glide)),
        Field::SrcBpm => (((c.src_bpm - 40.0) / 200.0).clamp(0.0, 1.0), if c.src_bpm > 0.0 { format!("{:.1}", c.src_bpm) } else { "?".into() }),
    }
}

fn field_set(c: &mut Chop, f: Field, n: f32) {
    let n = n.clamp(0.0, 1.0);
    match f {
        Field::Start => c.start = n,
        Field::End => c.end = n,
        Field::FadeIn => c.fade_in = n * 2.0,
        Field::FadeOut => c.fade_out = n * 2.0,
        Field::LoopStart => c.loop_start = n,
        Field::LoopEnd => c.loop_end = n,
        Field::Xfade => c.xfade = n * n * 2.0,
        Field::Attack => c.adsr.attack = n * n * 2.0,
        Field::Decay => c.adsr.decay = n * n * 2.0,
        Field::Sustain => c.adsr.sustain = n,
        Field::Release => c.adsr.release = n * n * 2.0,
        Field::Reso => c.reso = n,
        Field::Glide => c.glide = n * n * 2.0,
        Field::SrcBpm => c.src_bpm = if n <= 0.0 { 0.0 } else { 40.0 + 200.0 * n },
    }
}

fn field_label(f: Field) -> &'static str {
    match f {
        Field::Start => "Start",
        Field::End => "End",
        Field::FadeIn => "Fade in",
        Field::FadeOut => "Fade out",
        Field::LoopStart => "Loop in",
        Field::LoopEnd => "Loop out",
        Field::Xfade => "Xfade",
        Field::Attack => "Atk",
        Field::Decay => "Dec",
        Field::Sustain => "Sus",
        Field::Release => "Rel",
        Field::Reso => "Reso",
        Field::Glide => "Glide",
        Field::SrcBpm => "BPM",
    }
}

fn default_field(f: Field) -> f32 {
    field_get(&Chop::default(), f).0
}

fn note_name(key: u8) -> String {
    const N: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", N[(key % 12) as usize], key as i32 / 12 - 1)
}

fn pick_text(c: &Chop, p: Pick) -> String {
    match p {
        Pick::Loop => format!("Loop: {}", c.loop_mode.name()),
        Pick::Filter => format!("Filter: {}", ["Off", "Low-pass", "High-pass", "Band-pass"][c.filter as usize]),
        Pick::Reverse => "Reverse".into(),
        Pick::Mono => "Mono".into(),
        Pick::Gate => "Gate".into(),
        Pick::Choke => "Choke".into(),
        Pick::Sync => "Sync to host".into(),
    }
}

fn pick_on(c: &Chop, p: Pick) -> Option<bool> {
    match p {
        Pick::Reverse => Some(c.reverse),
        Pick::Mono => Some(c.mono),
        Pick::Gate => Some(c.gate),
        Pick::Choke => Some(c.choke),
        Pick::Sync => Some(c.sync),
        _ => None,
    }
}

fn pick_step(c: &mut Chop, p: Pick, back: bool) {
    fn cycle(v: usize, n: usize, back: bool) -> usize {
        if back { (v + n - 1) % n } else { (v + 1) % n }
    }
    match p {
        Pick::Loop => c.loop_mode = Loop::ALL[cycle(c.loop_mode as usize, Loop::ALL.len(), back)],
        Pick::Filter => {
            let all = [FilterKind::Off, FilterKind::Lp, FilterKind::Hp, FilterKind::Bp];
            c.filter = all[cycle(c.filter as usize, all.len(), back)];
        }
        Pick::Reverse => c.reverse = !c.reverse,
        Pick::Mono => c.mono = !c.mono,
        Pick::Gate => c.gate = !c.gate,
        Pick::Choke => c.choke = !c.choke,
        Pick::Sync => c.sync = !c.sync,
    }
}

/// The switches the mode uses.
fn picks_of(m: Mode) -> &'static [Pick] {
    match m {
        Mode::Classic => &[Pick::Loop, Pick::Reverse, Pick::Mono],
        Mode::OneShot => &[Pick::Reverse, Pick::Gate],
        Mode::Slice => &[Pick::Reverse, Pick::Gate, Pick::Choke, Pick::Sync],
    }
}

impl ChopUi {
    pub fn new(params: Arc<ChopParams>, shared: Arc<Shared>, ctx: Option<GuiContext>) -> ChopUi {
        let chop = shared.snapshot();
        let logic = Logic::new(&*params, ctx);
        ChopUi { _params: params, shared, logic, chop, hits: Vec::new(), drag: Drag::None, hover: None, mouse: (0.0, 0.0), browser: None, view: (0.0, 1.0), peaks: None, note: String::new() }
    }

    fn edit(&mut self, f: impl FnOnce(&mut Chop)) {
        self.shared.edit(f);
        self.chop = self.shared.snapshot();
    }

    fn at(&self, x: f32, y: f32) -> Option<Act> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    fn frames(&self) -> usize {
        self.chop.clip.as_ref().map_or(0, |c| c.frames())
    }

    /// The x of a fraction of the sound's length in the waveform, and back.
    fn x_of(&self, frac: f32) -> f32 {
        WX + (frac - self.view.0) / (self.view.1 - self.view.0).max(1e-6) * WW
    }

    fn frac_at(&self, x: f32) -> f32 {
        (self.view.0 + (x - WX) / WW * (self.view.1 - self.view.0)).clamp(0.0, 1.0)
    }

    /// A key that plays what is at `frac` of the sound: the slice there, or (without slices) the mode's usual key.
    fn key_at(&self, frac: f32) -> u8 {
        match self.chop.mode {
            Mode::Slice => self.chop.slice_at((frac * self.frames() as f32) as usize).map_or(BASE_NOTE, |i| BASE_NOTE + i as u8),
            Mode::Classic => self.chop.root,
            Mode::OneShot => 60,
        }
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

    /// The outline of the view: the peak of each pixel column.
    fn outline(&mut self) -> Vec<f32> {
        let Some(clip) = self.chop.clip.clone() else { return Vec::new() };
        let cols = WW as usize;
        let key = (Arc::as_ptr(&clip) as usize, (self.view.0.to_bits(), self.view.1.to_bits()), cols);
        if let Some((p, v, n, out)) = &self.peaks
            && (*p, *v, *n) == key
        {
            return out.clone();
        }
        let len = clip.frames().max(1);
        let (a0, a1) = (self.view.0 as f64 * len as f64, self.view.1 as f64 * len as f64);
        let out: Vec<f32> = (0..cols)
            .map(|b| {
                let s = (a0 + (a1 - a0) * b as f64 / cols as f64) as usize;
                let e = ((a0 + (a1 - a0) * (b + 1) as f64 / cols as f64) as usize).max(s + 1).min(len);
                (s.min(len - 1)..e).map(|i| clip.left[i].abs().max(clip.right[i].abs())).fold(0.0, f32::max)
            })
            .collect();
        self.peaks = Some((key.0, key.1, key.2, out.clone()));
        out
    }

    fn draw(&mut self, c: &mut Canvas) {
        self.hits.clear();
        self.chop = self.shared.snapshot();
        c.clear(BG);
        let big = Font::new(15);
        let small = Font::new(10);
        let mid = Font::new(12);
        c.fill_rect(Rect::new(0.0, 0.0, W as f32, 58.0), PANEL);
        c.text(big, 14.0, 15.0, TEXT, "Eros Chopper");
        let name = if self.chop.name.is_empty() { "no sound loaded" } else { self.chop.name.as_str() };
        c.text_clip(mid, 130.0, 18.0, 150.0, DIM, name);
        c.text_right(small, W as f32 - 90.0, 12.0, FAINT, &format!("{:.0} % cpu", self.shared.cpu() * 100.0));
        self.chip(c, Rect::new(290.0, 16.0, 56.0, ROW), "Files", None, Act::Files);
        self.chip(c, Rect::new(352.0, 16.0, 72.0, ROW), "Save .echop", None, Act::SaveChop);
        self.chip(c, Rect::new(430.0, 16.0, 76.0, ROW), "To .eaudio", None, Act::Eaudio);
        self.chip(c, Rect::new(512.0, 16.0, 120.0, ROW), "Slices to MIDI file", None, Act::Midi);
        self.param_knob(c, W as f32 - 76.0, 0.0, "Master", "gain");

        // Mode and its switches
        for (i, m) in Mode::ALL.iter().enumerate() {
            self.chip(c, Rect::new(14.0 + 92.0 * i as f32, 68.0, 86.0, ROW), m.name(), Some(self.chop.mode == *m), Act::Mode(*m));
        }
        let mut x = 300.0;
        for p in picks_of(self.chop.mode) {
            let text = pick_text(&self.chop, *p);
            let w = 18.0 + 6.5 * text.len() as f32;
            self.chip(c, Rect::new(x, 68.0, w, ROW), &text, pick_on(&self.chop, *p), Act::Pick(*p));
            x += w + 6.0;
        }
        if self.chop.mode == Mode::Classic {
            let r = self.chop.root;
            self.chip(c, Rect::new(x, 68.0, 120.0, ROW), &format!("Root: {} ({r})", note_name(r)), None, Act::Root(1));
        }
        self.draw_wave(c);

        // Cutting and re-timing
        let y = WY + WH + 10.0;
        c.text(small, 14.0, y + 6.0, FAINT, "Cut");
        let cuts: [(&str, Cut); 9] = [("Transients", Cut::Transients(6.0)), ("Soft", Cut::Transients(3.0)), ("1/4", Cut::Grid(1.0)), ("1/8", Cut::Grid(0.5)), ("1/16", Cut::Grid(0.25)), ("4", Cut::Even(4)), ("8", Cut::Even(8)), ("16", Cut::Even(16)), ("Clear", Cut::Clear)];
        let mut x = 44.0;
        for (t, cut) in cuts {
            let w = 14.0 + 6.5 * t.len() as f32;
            self.chip(c, Rect::new(x, y, w, ROW), t, None, Act::Cut(cut));
            x += w + 4.0;
        }
        c.text(small, 14.0, y + 34.0, FAINT, "Time");
        let res: [(&str, Retime); 8] = [("Detect BPM", Retime::Detect), ("Fit to host", Retime::Fit), ("x0.5", Retime::Stretch(0.5)), ("x2", Retime::Stretch(2.0)), ("-12 st", Retime::Pitch(-12.0)), ("-1 st", Retime::Pitch(-1.0)), ("+1 st", Retime::Pitch(1.0)), ("+12 st", Retime::Pitch(12.0))];
        let mut x = 44.0;
        for (t, r) in res.iter() {
            let w = 14.0 + 6.5 * t.len() as f32;
            self.chip(c, Rect::new(x, y + 28.0, w, ROW), t, None, Act::Retime(*r));
            x += w + 4.0;
        }
        c.text(small, x + 8.0, y + 34.0, FAINT, "(re-times the sound itself: stretch keeps the pitch, st keeps the length)");

        // The knobs
        let step = KNOB + 22.0;
        let ky = y + 64.0;
        c.text(small, 14.0, ky - 2.0, FAINT, "Sound");
        let row1 = [Field::Start, Field::End, Field::FadeIn, Field::FadeOut, Field::Attack, Field::Decay, Field::Sustain, Field::Release];
        let mut row2 = vec![Field::Reso, Field::SrcBpm];
        if self.chop.mode == Mode::Classic {
            row2.extend([Field::LoopStart, Field::LoopEnd, Field::Xfade, Field::Glide]);
        }
        for (j, f) in row1.iter().enumerate() {
            let (n, t) = field_get(&self.chop, *f);
            self.knob(c, 14.0 + step * j as f32, ky + 10.0, field_label(*f), n, &t, Act::Knob(*f));
        }
        for (j, f) in row2.iter().enumerate() {
            let (n, t) = field_get(&self.chop, *f);
            self.knob(c, 14.0 + step * j as f32, ky + 74.0, field_label(*f), n, &t, Act::Knob(*f));
        }
        let ft = pick_text(&self.chop, Pick::Filter);
        self.chip(c, Rect::new(14.0 + step * row2.len() as f32 + 6.0, ky + 90.0, 130.0, ROW), &ft, None, Act::Pick(Pick::Filter));
        // The host's controls
        c.fill_rrect(Rect::new(14.0 + step * 8.0 + 6.0, ky, 300.0, 138.0), 8.0, PANEL);
        c.text(small, 14.0 + step * 8.0 + 18.0, ky + 6.0, FAINT, "Host (automatable)");
        for (j, (id, label)) in [("vol", "Volume"), ("pan", "Pan"), ("pitch", "Pitch"), ("cutoff", "Cutoff")].iter().enumerate() {
            self.param_knob(c, 14.0 + step * 8.0 + 18.0 + 70.0 * (j % 4) as f32, ky + 24.0 + 0.0 * j as f32, label, id);
        }
        let hint = match self.chop.mode {
            Mode::Classic => "Classic: play the sound on the keys; the loop holds a note as long as the key is down.",
            Mode::OneShot => "One-Shot: any key plays the whole sound; Gate lets a note-off cut it.",
            Mode::Slice => "Slice: each slice is on a key from C2 (36); Sync plays at the host's tempo.",
        };
        c.text(small, 14.0 + step * 8.0 + 18.0, ky + 100.0, FAINT, hint);
        c.text_clip(small, 14.0, H as f32 - 22.0, W as f32 - 28.0, DIM, &self.note);
        if self.browser.is_some() {
            self.draw_browser(c);
        }
    }

    fn draw_wave(&mut self, c: &mut Canvas) {
        let area = Rect::new(WX, WY, WW, WH);
        c.fill_rrect(area, 6.0, TRACK);
        self.hits.push((area, Act::Wave));
        let mid = WY + WH * 0.5;
        if self.chop.clip.is_none() {
            c.text_center(Font::new(12), area, FAINT, "Open a sound with Files (wav, flac, ogg, mp3, aiff, .eaudio)");
            return;
        }
        let n = self.frames() as f32;
        c.push_clip(area);
        // The part outside start / end is dimmed later; the slices come first, as coloured bands.
        let slices = self.chop.slices.clone();
        if self.chop.mode == Mode::Slice {
            for (i, s) in slices.iter().enumerate() {
                let a = self.x_of(*s as f32 / n);
                let z = self.x_of(slices.get(i + 1).map_or(self.chop.end, |e| *e as f32 / n));
                let col = SLICE_COLORS[i % SLICE_COLORS.len()];
                let on = self.shared.lit() >> i & 1 == 1;
                c.fill_rect(Rect::new(a, WY, (z - a).max(1.0), WH), col.with_alpha(if on { 90 } else { 34 }));
            }
        }
        let peaks = self.outline();
        for (i, p) in peaks.iter().enumerate() {
            let h = (p * WH * 0.46).max(0.5);
            c.line(WX + i as f32 + 0.5, mid - h, WX + i as f32 + 0.5, mid + h, 1.0, WAVE);
        }
        // What is not played
        let (sx, ex) = (self.x_of(self.chop.start), self.x_of(self.chop.end));
        c.fill_rect(Rect::new(WX, WY, (sx - WX).max(0.0), WH), BG.with_alpha(150));
        c.fill_rect(Rect::new(ex, WY, (WX + WW - ex).max(0.0), WH), BG.with_alpha(150));
        let mark = |c: &mut Canvas, frac: f32, col: Color, top: bool, text: &str, x: &Self| {
            let px = x.x_of(frac);
            c.line(px, WY, px, WY + WH, 1.5, col);
            let y = if top { WY } else { WY + WH - 12.0 };
            c.fill_rect(Rect::new(px - 3.0, y, 7.0, 12.0), col);
            if !text.is_empty() {
                c.text(Font::new(9), px + 5.0, y + 1.0, col, text);
            }
        };
        if self.chop.mode == Mode::Slice {
            for (i, s) in slices.iter().enumerate() {
                let col = SLICE_COLORS[i % SLICE_COLORS.len()];
                let px = self.x_of(*s as f32 / n);
                c.line(px, WY, px, WY + WH, 1.0, col);
                c.fill_rect(Rect::new(px, WY, 16.0, 12.0), col);
                c.text(Font::new(9), px + 3.0, WY + 1.0, BG, &(i + 1).to_string());
            }
        }
        mark(c, self.chop.start, START, true, "start", self);
        mark(c, self.chop.end, END, false, "end", self);
        if self.chop.mode == Mode::Classic && self.chop.loop_mode != Loop::Off {
            mark(c, self.chop.loop_start, LOOP, true, "loop", self);
            mark(c, self.chop.loop_end, LOOP, false, "loop", self);
        }
        let secs = n / self.chop.clip.as_ref().map_or(1.0, |c| c.rate as f32);
        {
            let fi = self.chop.start + self.chop.fade_in / secs;
            let fo = self.chop.end - self.chop.fade_out / secs;
            let (a, b) = (self.x_of(fi), self.x_of(fo));
            c.line(sx, WY + WH, a, WY + 14.0, 1.0, FADE);
            c.line(b, WY + 14.0, ex, WY + WH, 1.0, FADE);
            c.fill_circle(a, WY + 14.0, 3.5, FADE);
            c.fill_circle(b, WY + 14.0, 3.5, FADE);
        }
        for cur in self.shared.cursors() {
            let px = self.x_of(cur);
            c.line(px, WY, px, WY + WH, 1.0, TEXT);
        }
        c.pop_clip();
        let zoom = 1.0 / (self.view.1 - self.view.0).max(1e-6);
        c.text_right(Font::new(10), WX + WW - 6.0, WY + WH - 14.0, FAINT, &format!("{secs:.2} s   zoom x{zoom:.1}   wheel: zoom, Shift+wheel: move"));
    }

    fn draw_browser(&mut self, c: &mut Canvas) {
        let area = Rect::new(WX - 6.0, WY - 8.0, WW + 12.0, 350.0);
        c.fill_rrect(area, 8.0, PANEL);
        c.stroke_rrect(area, 8.0, 1.0, ACCENT);
        let Some(b) = &self.browser else { return };
        let (dir, entries, scroll) = (b.dir.to_string_lossy().into_owned(), b.entries.clone(), b.scroll);
        let small = Font::new(11);
        c.text_clip(small, area.x + 12.0, area.y + 10.0, area.w - 120.0, TEXT, &format!("Sound or .echop:  {dir}"));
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
            let color = if *is_dir { ACCENT } else if name.ends_with(".echop") || name.ends_with(".eaudio") { WAVE } else { TEXT };
            c.text_clip(small, r.x + 8.0, y + 3.0, r.w - 16.0, color, &if *is_dir { format!("{name}/") } else { name.clone() });
            self.hits.push((r.intersect(&list), act));
        }
        if entries.is_empty() {
            c.text(small, list.x + 12.0, list.y + 10.0, FAINT, "no sounds or folders here");
        }
        c.pop_clip();
    }

    // ----- the file list

    fn open_browser(&mut self) {
        let from = Path::new(&self.chop.path).parent().filter(|d| d.is_dir()).map(Path::to_path_buf);
        let last = last_dir().lock().ok().and_then(|d| d.clone());
        let dir = from.or(last).or_else(home).unwrap_or_else(|| PathBuf::from("/"));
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
        let result = if name.ends_with(".echop") { std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| self.shared.set_text(&t)) } else { self.shared.load(&path.to_string_lossy()) };
        match result {
            Ok(()) => {
                self.note = format!("loaded {name}");
                self.browser = None;
                self.chop = self.shared.snapshot();
                self.view = (0.0, 1.0);
                self.peaks = None;
            }
            Err(e) => self.note = e,
        }
    }

    // ----- actions

    fn cut(&mut self, cut: Cut) {
        if self.chop.clip.is_none() {
            self.note = "load a sound first".into();
            return;
        }
        let host = self.shared.host_bpm();
        let mut count = 0;
        self.edit(|c| {
            count = match cut {
                Cut::Transients(db) => c.slice_by_transients(db),
                Cut::Grid(beats) => {
                    let bpm = if c.src_bpm > 0.0 { c.src_bpm } else if host > 0.0 { host } else { 120.0 };
                    c.slice_by_grid(f64::from(beats), bpm)
                }
                Cut::Even(n) => c.slice_evenly(n),
                Cut::Clear => {
                    c.slices.clear();
                    0
                }
            };
        });
        self.note = if matches!(cut, Cut::Clear) { "slices cleared".into() } else { format!("{count} slices") };
    }

    fn retime(&mut self, r: Retime) {
        if self.chop.clip.is_none() {
            self.note = "load a sound first".into();
            return;
        }
        let result = match r {
            Retime::Detect => {
                let frames = self.frames();
                let rate = self.chop.clip.as_ref().map_or(44100, |c| c.rate);
                let (beats, bpm) = os_dsp::transients::guess_tempo(frames, rate);
                self.edit(|c| c.src_bpm = bpm);
                self.note = format!("{beats:.0} beats at {bpm:.1} BPM (guessed from the length: set BPM if it is wrong)");
                return;
            }
            Retime::Fit => self.shared.fit_to_host().map(|ratio| format!("stretched x{ratio:.3} to the host's tempo")),
            Retime::Pitch(st) => self.shared.retime(1.0, st, true).map(|()| format!("shifted {st:+} semitones, same length")),
            Retime::Stretch(k) => self.shared.retime(k, 0.0, false).map(|()| format!("stretched x{k}, same pitch")),
        };
        self.note = result.unwrap_or_else(|e| e);
        self.chop = self.shared.snapshot();
        self.peaks = None;
    }

    fn save_chop(&mut self) {
        let text = self.shared.text_now();
        let dir = self.shared.dir.clone();
        let stem: String = if self.chop.name.is_empty() { "chop".into() } else { self.chop.name.chars().map(|ch| if ch.is_alphanumeric() || " -_".contains(ch) { ch } else { '_' }).collect() };
        let mut path = dir.join(format!("{stem}.echop"));
        let mut n = 2;
        while path.exists() {
            path = dir.join(format!("{stem} {n}.echop"));
            n += 1;
        }
        self.note = match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, text)) {
            Ok(()) => format!("saved {}", path.display()),
            Err(e) => format!("could not save: {e}"),
        };
    }

    // ----- events

    /// What the pointer is on in the waveform (markers within [`GRAB`] pixels, nearest first).
    fn grab_at(&self, x: f32, y: f32) -> Option<Grab> {
        self.chop.clip.as_ref()?;
        let n = self.frames() as f32;
        let secs = n / self.chop.clip.as_ref().map_or(1.0, |c| c.rate as f32);
        let mut best: Option<(f32, Grab)> = None;
        let mut offer = |px: f32, g: Grab, ok: bool| {
            let d = (px - x).abs();
            if ok && d <= GRAB && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, g));
            }
        };
        let (fi, fo) = (self.x_of(self.chop.start + self.chop.fade_in / secs), self.x_of(self.chop.end - self.chop.fade_out / secs));
        // The fade handles sit near the top and take precedence there.
        offer(fi, Grab::FadeIn, (y - (WY + 14.0)).abs() <= 8.0);
        offer(fo, Grab::FadeOut, (y - (WY + 14.0)).abs() <= 8.0);
        offer(self.x_of(self.chop.start), Grab::Start, true);
        offer(self.x_of(self.chop.end), Grab::End, true);
        if self.chop.mode == Mode::Classic && self.chop.loop_mode != Loop::Off {
            offer(self.x_of(self.chop.loop_start), Grab::LoopStart, true);
            offer(self.x_of(self.chop.loop_end), Grab::LoopEnd, true);
        }
        if self.chop.mode == Mode::Slice {
            for (i, s) in self.chop.slices.iter().enumerate() {
                offer(self.x_of(*s as f32 / n), Grab::Slice(i), true);
            }
        }
        best.map(|(_, g)| g)
    }

    fn move_marker(&mut self, g: Grab, frac: f32) {
        let secs = self.frames() as f32 / self.chop.clip.as_ref().map_or(1.0, |c| c.rate as f32);
        let n = self.frames();
        self.edit(|c| match g {
            Grab::Start => c.start = frac.min(c.end),
            Grab::End => c.end = frac.max(c.start),
            Grab::LoopStart => c.loop_start = frac.min(c.loop_end),
            Grab::LoopEnd => c.loop_end = frac.max(c.loop_start),
            Grab::FadeIn => c.fade_in = ((frac - c.start).max(0.0) * secs).min(2.0 * 5.0),
            Grab::FadeOut => c.fade_out = ((c.end - frac).max(0.0) * secs).min(2.0 * 5.0),
            Grab::Slice(i) => {
                let lo = if i == 0 { 0 } else { c.slices[i - 1] + 1 };
                let hi = c.slices.get(i + 1).map_or(n.saturating_sub(1), |s| s.saturating_sub(1));
                if i < c.slices.len() {
                    c.slices[i] = ((frac * n as f32) as usize).clamp(lo, hi.max(lo));
                }
            }
        });
    }

    fn down(&mut self, x: f32, y: f32, right: bool, dbl: bool, _shift: bool) -> bool {
        self.mouse = (x, y);
        let Some(a) = self.at(x, y) else { return false };
        match a {
            Act::Param(_) => self.logic.down(x, y, right, dbl && !right),
            Act::Wave if self.browser.is_none() => self.down_wave(x, y, right, dbl),
            Act::Wave => false,
            Act::Mode(m) => {
                self.edit(|c| c.mode = m);
                true
            }
            Act::Knob(f) => {
                if dbl {
                    self.edit(|c| field_set(c, f, default_field(f)));
                } else {
                    let n0 = field_get(&self.chop, f).0;
                    self.drag = Drag::Knob { field: f, y0: y, n0 };
                }
                true
            }
            Act::Pick(p) => {
                self.edit(|c| pick_step(c, p, right));
                true
            }
            Act::Root(_) => {
                self.edit(|c| c.root = (i32::from(c.root) + if right { -1 } else { 1 }).clamp(0, 127) as u8);
                true
            }
            Act::Cut(cut) => {
                self.cut(cut);
                true
            }
            Act::Retime(r) => {
                self.retime(r);
                true
            }
            Act::Files => {
                self.open_browser();
                true
            }
            Act::SaveChop => {
                self.save_chop();
                true
            }
            Act::Eaudio => {
                self.note = match self.shared.compile_eaudio() {
                    Ok(p) => format!("compiled to {}", p.display()),
                    Err(e) => e,
                };
                true
            }
            Act::Midi => {
                self.note = match self.shared.dump_midi() {
                    Ok(p) => format!("slices written to {} (import it on a pattern)", p.display()),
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

    fn down_wave(&mut self, x: f32, y: f32, right: bool, dbl: bool) -> bool {
        if self.chop.clip.is_none() {
            self.open_browser();
            return true;
        }
        let grab = self.grab_at(x, y);
        if right {
            if let Some(Grab::Slice(i)) = grab {
                self.edit(|c| {
                    if c.slices.len() > 1 {
                        c.slices.remove(i);
                    }
                });
            }
            return true;
        }
        if let Some(g) = grab {
            self.drag = Drag::Marker(g);
            return true;
        }
        let frac = self.frac_at(x);
        if dbl && self.chop.mode == Mode::Slice {
            let at = (frac * self.frames() as f32) as usize;
            if self.chop.slices.len() < MAX_SLICES {
                self.edit(|c| {
                    if c.slices.is_empty() {
                        c.slices.push(0);
                    }
                    c.slices.push(at);
                });
            }
        }
        let key = self.key_at(frac);
        self.shared.press(key);
        self.drag = Drag::Key(key);
        true
    }

    fn moved(&mut self, x: f32, y: f32, shift: bool) -> bool {
        self.mouse = (x, y);
        if self.logic.dragging() {
            return self.logic.moved(x, y, shift);
        }
        match self.drag {
            Drag::Knob { field, y0, n0 } => {
                self.edit(|c| field_set(c, field, dragged(n0, y0 - y, shift)));
                return true;
            }
            Drag::Marker(g) => {
                let f = self.frac_at(x);
                self.move_marker(g, f);
                return true;
            }
            Drag::Key(_) => return false,
            Drag::None => {}
        }
        let now = self.at(x, y);
        std::mem::replace(&mut self.hover, now) != now
    }

    fn up(&mut self) -> bool {
        let changed = self.logic.up();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Key(k) => {
                self.shared.release(k);
                true
            }
            Drag::Knob { .. } | Drag::Marker(_) => true,
            Drag::None => changed,
        }
    }

    fn wheel(&mut self, x: f32, y: f32, notches: f32, shift: bool) -> bool {
        if let Some(b) = &mut self.browser {
            let max = (b.entries.len() as f32 * 20.0 - 270.0).max(0.0);
            b.scroll = (b.scroll - notches * 40.0).clamp(0.0, max);
            return true;
        }
        match self.at(x, y) {
            Some(Act::Param(_)) => self.logic.wheel(x, y, notches, shift),
            Some(Act::Knob(f)) => {
                let n = field_get(&self.chop, f).0;
                let d = notches * if shift { 0.002 } else { 0.02 };
                self.edit(|c| field_set(c, f, n + d));
                true
            }
            Some(Act::Wave) => {
                let span = self.view.1 - self.view.0;
                if shift {
                    let d = -notches * span * 0.15;
                    let a = (self.view.0 + d).clamp(0.0, 1.0 - span);
                    self.view = (a, a + span);
                } else {
                    let at = self.frac_at(x);
                    let new = (span * 0.8f32.powf(notches)).clamp(0.002, 1.0);
                    let a = (at - (at - self.view.0) / span * new).clamp(0.0, 1.0 - new);
                    self.view = (a, a + new);
                }
                true
            }
            _ => false,
        }
    }
}

impl App for ChopUi {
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

/// The editor of an Eros Chopper instance.
pub fn new(params: Arc<ChopParams>, shared: Arc<Shared>) -> AppEditor {
    AppEditor::new((W, H), Arc::new(move |ctx| Box::new(ChopUi::new(params.clone(), shared.clone(), Some(ctx)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nice_plug::prelude::Params;
    use std::sync::RwLock;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("eros-chopper-ui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn wav(dir: &Path) -> String {
        let mut x = Vec::new();
        for hz in [200.0f32, 400.0, 800.0, 1600.0] {
            for i in 0..24000 {
                let v = (std::f32::consts::TAU * hz * i as f32 / 48000.0).sin() * 0.7 * (-(i as f32) / 48000.0 * 6.0).exp().max(0.05);
                x.extend([v, v]);
            }
        }
        let path = dir.join("break.wav");
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(&path).unwrap(), 48000, &x).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn ui_with(dir: &Path, load: bool) -> ChopUi {
        let params = Arc::new(ChopParams::default());
        let mut shared = Shared::new(Arc::new(RwLock::new(String::new())));
        shared.dir = dir.join("out");
        let shared = Arc::new(shared);
        if load {
            shared.load(&wav(dir)).unwrap();
        }
        let mut ui = ChopUi::new(params, shared, None);
        redraw(&mut ui);
        ui
    }

    fn redraw(ui: &mut ChopUi) {
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        ui.draw(&mut c);
        if let Some(path) = std::env::var_os("EROS_CHOPPER_PICTURE") {
            let mut px = vec![0u32; (W * H) as usize];
            c.copy_to_xrgb(&mut px);
            let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
            let _ = std::fs::write(path, bytes);
        }
    }

    fn find(ui: &ChopUi, f: impl Fn(&Act) -> bool) -> Rect {
        ui.hits.iter().find(|(_, a)| f(a)).unwrap_or_else(|| panic!("no such control")).0
    }

    fn click_on(ui: &mut ChopUi, f: impl Fn(&Act) -> bool) {
        let r = find(ui, f);
        ui.down(r.cx(), r.cy(), false, false, false);
        ui.up();
        redraw(ui);
    }

    #[test]
    fn every_control_is_inside_the_window_and_every_host_control_exists() {
        let d = tmp("bounds");
        for mode in Mode::ALL {
            let mut ui = ui_with(&d, true);
            ui.edit(|c| c.mode = mode);
            redraw(&mut ui);
            for (r, a) in &ui.hits {
                assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= W as f32 && r.bottom() <= H as f32, "{mode:?} {a:?} {r:?}");
            }
            let all: std::collections::HashSet<String> = ChopParams::default().param_map().into_iter().map(|(id, _, _)| id).collect();
            for (_, a) in &ui.hits {
                if let Act::Param(id) = a {
                    assert!(all.contains(*id), "{id}");
                }
            }
        }
        let ui = ui_with(&d, false);
        assert!(ui.hits.iter().any(|(_, a)| *a == Act::Wave));
    }

    #[test]
    fn the_mode_chips_and_switches_edit_the_setting() {
        let d = tmp("modes");
        let mut ui = ui_with(&d, true);
        click_on(&mut ui, |a| *a == Act::Mode(Mode::Classic));
        assert_eq!(ui.shared.snapshot().mode, Mode::Classic);
        click_on(&mut ui, |a| *a == Act::Pick(Pick::Loop));
        assert_eq!(ui.shared.snapshot().loop_mode, Loop::Forward);
        click_on(&mut ui, |a| *a == Act::Pick(Pick::Mono));
        assert!(ui.shared.snapshot().mono);
        click_on(&mut ui, |a| *a == Act::Root(1));
        assert_eq!(ui.shared.snapshot().root, 61);
        click_on(&mut ui, |a| *a == Act::Mode(Mode::Slice));
        assert!(ui.hits.iter().any(|(_, a)| *a == Act::Pick(Pick::Sync)));
        assert!(!ui.hits.iter().any(|(_, a)| *a == Act::Pick(Pick::Mono)), "mono is a Classic switch");
        click_on(&mut ui, |a| *a == Act::Pick(Pick::Filter));
        assert_eq!(ui.shared.snapshot().filter, FilterKind::Lp);
    }

    #[test]
    fn a_knob_drag_and_a_double_click_edit_and_reset() {
        let d = tmp("knobs");
        let mut ui = ui_with(&d, true);
        let r = find(&ui, |a| *a == Act::Knob(Field::Sustain));
        ui.down(r.cx(), r.cy(), false, false, false);
        ui.moved(r.cx(), r.cy() + 60.0, false);
        ui.up();
        let low = ui.shared.snapshot().adsr.sustain;
        assert!(low < 0.7, "{low}");
        ui.down(r.cx(), r.cy(), false, true, false);
        ui.up();
        assert_eq!(ui.shared.snapshot().adsr.sustain, 1.0);
    }

    #[test]
    fn the_cut_buttons_make_slices_and_markers_move_add_and_remove_them() {
        let d = tmp("cuts");
        let mut ui = ui_with(&d, true);
        assert_eq!(ui.shared.snapshot().slices.len(), 4, "cut when loaded");
        click_on(&mut ui, |a| *a == Act::Cut(Cut::Even(8)));
        assert_eq!(ui.shared.snapshot().slices.len(), 8);
        click_on(&mut ui, |a| *a == Act::Cut(Cut::Clear));
        assert!(ui.shared.snapshot().slices.is_empty());
        click_on(&mut ui, |a| *a == Act::Cut(Cut::Even(4)));
        // Drag the second slice's line a little to the right.
        let before = ui.shared.snapshot().slices[1];
        let px = ui.x_of(before as f32 / ui.frames() as f32);
        ui.down(px, WY + 100.0, false, false, false);
        ui.moved(px + 100.0, WY + 100.0, false);
        ui.up();
        let after = ui.shared.snapshot().slices[1];
        assert!(after > before + 5000, "{before} -> {after}");
        // Double-click between two lines cuts a new slice; a right click on a line removes it.
        let mid = ui.x_of((ui.shared.snapshot().slices[3] as f32 + 8000.0) / ui.frames() as f32);
        ui.down(mid, WY + 100.0, false, true, false);
        ui.up();
        assert_eq!(ui.shared.snapshot().slices.len(), 5);
        redraw(&mut ui);
        let px = ui.x_of(ui.shared.snapshot().slices[2] as f32 / ui.frames() as f32);
        ui.down(px, WY + 100.0, true, false, false);
        ui.up();
        assert_eq!(ui.shared.snapshot().slices.len(), 4);
    }

    #[test]
    fn start_end_and_fade_markers_drag_and_a_click_in_a_slice_plays_it() {
        let d = tmp("markers");
        let mut ui = ui_with(&d, true);
        ui.edit(|c| c.mode = Mode::OneShot);
        redraw(&mut ui);
        let sx = ui.x_of(0.0);
        ui.down(sx + 1.0, WY + 100.0, false, false, false);
        ui.moved(sx + 200.0, WY + 100.0, false);
        ui.up();
        let c = ui.shared.snapshot();
        assert!((c.start - 200.0 / WW).abs() < 0.01, "{}", c.start);
        let ex = ui.x_of(1.0);
        ui.down(ex - 1.0, WY + 100.0, false, false, false);
        ui.moved(ex - 301.0, WY + 100.0, false);
        ui.up();
        assert!((ui.shared.snapshot().end - (1.0 - 300.0 / WW)).abs() < 0.01);
        // The fade-in handle.
        ui.edit(|c| c.fade_in = 0.1);
        redraw(&mut ui);
        let secs = ui.frames() as f32 / 48000.0;
        let fx = ui.x_of(ui.chop.start + 0.1 / secs);
        ui.down(fx, WY + 14.0, false, false, false);
        ui.moved(fx + 150.0, WY + 14.0, false);
        ui.up();
        assert!(ui.shared.snapshot().fade_in > 0.3);
        // Slice mode: a click on the third slice presses its key.
        ui.edit(|c| c.mode = Mode::Slice);
        redraw(&mut ui);
        let x = ui.x_of(0.6);
        ui.down(x, WY + 100.0, false, false, false);
        assert_eq!(ui.drag, Drag::Key(BASE_NOTE + 2));
        ui.up();
    }

    #[test]
    fn the_wheel_zooms_at_the_pointer_and_shift_moves_along() {
        let d = tmp("zoom");
        let mut ui = ui_with(&d, true);
        let x = WX + WW * 0.5;
        ui.wheel(x, WY + 50.0, 3.0, false);
        let (a, z) = ui.view;
        assert!(z - a < 0.6 && a > 0.0 && z < 1.0, "{a} {z}");
        assert!(((a + z) / 2.0 - 0.5).abs() < 0.05, "stays centred on the pointer");
        ui.wheel(x, WY + 50.0, -1.0, true);
        assert!(ui.view.0 > a, "moved along (a wheel notch down goes right)");
        ui.wheel(x, WY + 50.0, -30.0, false);
        assert_eq!(ui.view, (0.0, 1.0));
        redraw(&mut ui);
    }

    #[test]
    fn retime_save_eaudio_and_midi_buttons_do_their_work() {
        let d = tmp("buttons");
        let mut ui = ui_with(&d, true);
        click_on(&mut ui, |a| *a == Act::Retime(Retime::Detect));
        assert!(ui.shared.snapshot().src_bpm > 0.0, "{}", ui.note);
        click_on(&mut ui, |a| *a == Act::Retime(Retime::Fit));
        assert!(ui.note.contains("host"), "{}", ui.note);
        let frames = ui.frames();
        click_on(&mut ui, |a| *a == Act::Retime(Retime::Stretch(2.0)));
        assert!((ui.frames() as f32 / frames as f32 - 2.0).abs() < 0.02);
        click_on(&mut ui, |a| *a == Act::SaveChop);
        assert!(ui.note.starts_with("saved"), "{}", ui.note);
        click_on(&mut ui, |a| *a == Act::Eaudio);
        assert!(ui.note.starts_with("compiled"), "{}", ui.note);
        click_on(&mut ui, |a| *a == Act::Midi);
        assert!(ui.note.starts_with("slices written"), "{}", ui.note);
        let files: Vec<String> = std::fs::read_dir(d.join("out")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        for ext in [".echop", ".eaudio", ".mid"] {
            assert!(files.iter().any(|f| f.ends_with(ext)), "{files:?}");
        }
    }

    #[test]
    fn the_file_list_loads_a_sound_and_a_saved_setting() {
        let d = tmp("files");
        let mut ui = ui_with(&d, false);
        wav(&d);
        click_on(&mut ui, |a| *a == Act::Files);
        ui.go(d.clone());
        redraw(&mut ui);
        click_on(&mut ui, |a| matches!(a, Act::Entry(_)));
        assert!(ui.browser.is_none(), "{}", ui.note);
        assert_eq!(ui.shared.snapshot().slices.len(), 4);
        click_on(&mut ui, |a| *a == Act::SaveChop);
        // Wipe the sound's setting by loading the saved text back.
        ui.edit(|c| c.slices.clear());
        let saved = std::fs::read_dir(d.join("out")).unwrap().flatten().next().unwrap().path();
        ui.shared.set_text(&std::fs::read_to_string(saved).unwrap()).unwrap();
        assert_eq!(ui.shared.snapshot().slices.len(), 4);
    }
}
