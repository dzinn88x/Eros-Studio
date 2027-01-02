// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros EQ's editor: the graph (the spectrum before and after the EQ, the curve, a point for each band) with a panel
//! for the band selected. Double-click the graph to add a band (a Low Cut at the far left, a High Cut at the far
//! right, else a Bell); drag a point for frequency and gain; the wheel over a point changes its Q; right-click a point
//! to remove the band. The 3D button turns the analyser into a waterfall (frequency across, level up, time into the
//! picture) coloured by stereo width; drag it to turn it, double-click to reset. Freeze holds the spectrum; the
//! largest peaks are marked with their frequency. Every edit goes to the host as a parameter change.

use std::collections::VecDeque;
use std::sync::Arc;

use nice_plug::context::gui::GuiContext;
use os_dsp::eq24::{Band, Eq, Kind, Place, BANDS, SLOPES};
use os_dsp::spectrum::{self, Analyzer, FFT_N};
use os_panel::app::{App, AppEditor, Event};
use os_panel::{dragged, Logic};
use os_theme::Color;
use os_ui::{Canvas, Font, Rect};

use crate::{EqParams, Shared};

pub const W: u32 = 1000;
pub const H: u32 = 604;

const BG: Color = Color::rgb(0x14161a);
const PANEL: Color = Color::rgb(0x1e2228);
const CARD: Color = Color::rgb(0x282d35);
const EDGE: Color = Color::rgb(0x3a4049);
const TEXT: Color = Color::rgb(0xd9dde3);
const DIM: Color = Color::rgb(0x8b929d);
const FAINT: Color = Color::rgb(0x4a505a);
const TRACK: Color = Color::rgb(0x101216);
const ACCENT: Color = Color::rgb(0x45d6c0);
const PRE: Color = Color::rgb(0x6b7380);
const MID_C: Color = Color::rgb(0x4aa8ff);
const SIDE_C: Color = Color::rgb(0xff8a3d);
const BAND_COLORS: [u32; 8] = [0xf0a030, 0xe8605a, 0xc86bd8, 0x6f8ff0, 0x3fc4b0, 0x6fd36f, 0xd8d35a, 0xf08a5a];

const GX: f32 = 14.0;
const GY: f32 = 44.0;
const GW: f32 = 972.0;
const GH: f32 = 350.0;
const PY: f32 = 410.0;
/// The EQ axis: +- this many dB.
const DB: f32 = 24.0;
const SPEC_MIN: f32 = -96.0;
const SPEC_MAX: f32 = -6.0;
/// How near (px) the pointer must be to a point to take it.
const GRAB: f32 = 11.0;
const HIST: usize = 40;
const HB: usize = spectrum::BANDS / 2;

fn band_color(i: usize) -> Color {
    Color::rgb(BAND_COLORS[i % 8])
}

/// Whether the kind's point moves in gain.
fn has_gain(k: Kind) -> bool {
    matches!(k, Kind::Bell | Kind::LowShelf | Kind::HighShelf | Kind::Tilt)
}

fn is_cut(k: Kind) -> bool {
    matches!(k, Kind::LowCut | Kind::HighCut)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Knob {
    Freq,
    Gain,
    Q,
    DynRange,
    DynThresh,
    Depth,
    Output,
}

impl Knob {
    fn id(self) -> &'static str {
        match self {
            Knob::Freq => "freq",
            Knob::Gain => "gain",
            Knob::Q => "q",
            Knob::DynRange => "dyn_range",
            Knob::DynThresh => "dyn_thresh",
            Knob::Depth => "depth",
            Knob::Output => "output",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Kind(Kind),
    Slope(u8),
    Place(Place),
    Knob(Knob),
    On,
    Solo,
    Auto,
    Natural,
    Freeze,
    View3d(bool),
}

#[derive(Clone, Debug, PartialEq)]
enum Drag {
    None,
    Node { band: usize, dx: f32, dy: f32 },
    Knob { id: String, y0: f32, n0: f32 },
    Rotate { x0: f32, y0: f32, yaw: f32, pitch: f32 },
}

pub struct EqUi {
    _params: Arc<EqParams>,
    shared: Arc<Shared>,
    logic: Logic,
    ids: Vec<[String; 10]>,
    /// The engine as the parameters set it: what the curve shows.
    eq: Eq,
    rate: f32,
    pre: Analyzer,
    post: Analyzer,
    bufs: [Vec<f32>; 4],
    sm_pre: [f32; spectrum::BANDS],
    sm_post: [f32; spectrum::BANDS],
    sm_width: [f32; spectrum::BANDS],
    history: VecDeque<[(f32, f32); HB]>,
    beat: u32,
    freeze: bool,
    view3d: bool,
    yaw: f32,
    pitch: f32,
    selected: Option<usize>,
    drag: Drag,
    hits: Vec<(Rect, Act)>,
    hover: Option<Act>,
    mouse: (f32, f32),
}

const KEYS: [&str; 10] = ["on", "type", "freq", "gain", "q", "slope", "place", "dyn_range", "dyn_thresh", "depth"];

impl EqUi {
    pub fn new(params: Arc<EqParams>, shared: Arc<Shared>, ctx: Option<GuiContext>) -> EqUi {
        let logic = Logic::new(&*params, ctx);
        let ids = (1..=BANDS).map(|n| std::array::from_fn(|k| format!("band_{n}_{}", KEYS[k]))).collect();
        let rate = shared.rate();
        let mut ui = EqUi {
            _params: params,
            shared,
            logic,
            ids,
            eq: Eq::new(rate),
            rate,
            pre: Analyzer::new(rate),
            post: Analyzer::new(rate),
            bufs: std::array::from_fn(|_| vec![0.0; FFT_N]),
            sm_pre: [spectrum::FLOOR_DB; spectrum::BANDS],
            sm_post: [spectrum::FLOOR_DB; spectrum::BANDS],
            sm_width: [0.0; spectrum::BANDS],
            history: VecDeque::new(),
            beat: 0,
            freeze: false,
            view3d: false,
            yaw: 0.35,
            pitch: 0.5,
            selected: None,
            drag: Drag::None,
            hits: Vec::new(),
            hover: None,
            mouse: (0.0, 0.0),
        };
        ui.sync_eq();
        ui
    }

    fn plain(&self, band: usize, key: usize) -> f32 {
        self.logic.vals.plain(&self.ids[band][key]).unwrap_or(0.0)
    }

    fn kind(&self, band: usize) -> Kind {
        Kind::ALL[(self.plain(band, 1).round() as usize).min(7)]
    }

    fn on(&self, band: usize) -> bool {
        self.plain(band, 0) > 0.5
    }

    fn band_values(&self, band: usize) -> Band {
        Band {
            on: self.on(band),
            kind: self.kind(band),
            freq: self.plain(band, 2),
            gain_db: self.plain(band, 3),
            q: self.plain(band, 4),
            slope: (self.plain(band, 5).round() as usize).min(SLOPES.len() - 1) as u8,
            place: Place::ALL[(self.plain(band, 6).round() as usize).min(4)],
            dyn_range_db: self.plain(band, 7),
            dyn_thresh_db: self.plain(band, 8),
            depth: self.plain(band, 9),
        }
    }

    /// The local engine from the parameter values (what the curve draws); true when something changed.
    fn sync_eq(&mut self) -> bool {
        let mut changed = false;
        for i in 0..BANDS {
            let b = self.band_values(i);
            if self.eq.bands[i] != b {
                self.eq.bands[i] = b;
                changed = true;
            }
        }
        let auto = self.logic.vals.plain("auto_gain").unwrap_or(0.0) > 0.5;
        if self.eq.auto_gain != auto {
            self.eq.auto_gain = auto;
            changed = true;
        }
        let phase = if self.logic.vals.plain("natural").unwrap_or(0.0) > 0.5 { os_dsp::eq24::Phase::Natural } else { os_dsp::eq24::Phase::Zero };
        if self.eq.phase != phase {
            self.eq.phase = phase;
            changed = true;
        }
        let solo = self.logic.vals.plain("solo").unwrap_or(0.0).round() as i32;
        self.eq.solo = (solo >= 1).then(|| solo as usize - 1);
        if changed {
            self.eq.update_all();
        }
        changed
    }

    // ----- coordinates

    fn x_of(f: f32) -> f32 {
        GX + spectrum::band_of(f) / spectrum::BANDS as f32 * GW
    }

    fn freq_at(x: f32) -> f32 {
        spectrum::F_MIN * (spectrum::F_MAX / spectrum::F_MIN).powf(((x - GX) / GW).clamp(0.0, 1.0))
    }

    fn y_of_db(g: f32) -> f32 {
        GY + GH / 2.0 - g / DB * GH / 2.0
    }

    fn db_at(y: f32) -> f32 {
        ((GY + GH / 2.0 - y) / (GH / 2.0) * DB).clamp(-DB, DB)
    }

    fn y_of_level(db: f32) -> f32 {
        GY + GH - ((db - SPEC_MIN) / (SPEC_MAX - SPEC_MIN)).clamp(0.0, 1.0) * GH
    }

    fn node(&self, band: usize) -> (f32, f32) {
        let b = self.eq.bands[band];
        (Self::x_of(b.freq), Self::y_of_db(if has_gain(b.kind) { b.gain_db } else { 0.0 }))
    }

    fn node_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..BANDS)
            .filter(|&i| self.eq.bands[i].on)
            .map(|i| {
                let (nx, ny) = self.node(i);
                (i, (nx - x).hypot(ny - y))
            })
            .filter(|&(_, d)| d <= GRAB)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    // ----- parameters

    fn set_plain(&mut self, band: usize, key: usize, plain: f32) {
        let id = self.ids[band][key].clone();
        if let Some(n) = self.logic.vals.to_norm(&id, plain) {
            self.logic.edit(&id, n);
        }
    }

    fn set_global(&mut self, id: &str, plain: f32) {
        if let Some(n) = self.logic.vals.to_norm(id, plain) {
            self.logic.edit(id, n);
        }
    }

    // ----- analyser

    fn analyse(&mut self) {
        if self.freeze {
            return;
        }
        let rate = self.shared.rate();
        if (rate - self.rate).abs() > 1.0 {
            self.rate = rate;
            self.pre.set_rate(rate);
            self.post.set_rate(rate);
        }
        self.shared.pre[0].latest(&mut self.bufs[0]);
        self.shared.pre[1].latest(&mut self.bufs[1]);
        self.shared.post[0].latest(&mut self.bufs[2]);
        self.shared.post[1].latest(&mut self.bufs[3]);
        self.pre.analyze(&self.bufs[0], &self.bufs[1]);
        self.post.analyze(&self.bufs[2], &self.bufs[3]);
        for k in 0..spectrum::BANDS {
            // Up at once, down at a fixed rate.
            self.sm_pre[k] = self.pre.level_db[k].max(self.sm_pre[k] - 1.6);
            self.sm_post[k] = self.post.level_db[k].max(self.sm_post[k] - 1.6);
            self.sm_width[k] += (self.post.width[k] - self.sm_width[k]) * 0.3;
        }
        self.beat += 1;
        if self.view3d && self.beat.is_multiple_of(2) {
            let row: [(f32, f32); HB] = std::array::from_fn(|k| {
                let (a, b) = (2 * k, 2 * k + 1);
                (self.sm_post[a].max(self.sm_post[b]), 0.5 * (self.sm_width[a] + self.sm_width[b]))
            });
            self.history.push_front(row);
            self.history.truncate(HIST);
        }
    }

    /// The strongest peaks of the output spectrum: (frequency, level).
    fn peaks(&self) -> Vec<(f32, f32)> {
        let s = &self.sm_post;
        let mut found: Vec<(usize, f32)> = Vec::new();
        for k in 8..spectrum::BANDS - 8 {
            let v = s[k];
            if v < -70.0 || !(k - 6..=k + 6).all(|j| s[j] <= v) {
                continue;
            }
            let floor = (k - 8..=k + 8).map(|j| s[j]).fold(f32::MAX, f32::min);
            if v - floor >= 8.0 {
                found.push((k, v));
            }
        }
        found.sort_by(|a, b| b.1.total_cmp(&a.1));
        found.truncate(3);
        found.into_iter().map(|(k, v)| (spectrum::band_edge(k), v)).collect()
    }

    // ----- painting

    fn chip(&mut self, c: &mut Canvas, r: Rect, text: &str, on: bool, act: Act) {
        let hot = self.hover == Some(act);
        let fill = if on { ACCENT } else if hot { EDGE } else { CARD };
        c.fill_rrect(r, 4.0, fill);
        c.stroke_rrect(r, 4.0, 1.0, EDGE);
        c.text_center(Font::new(11), r, if on { BG } else { TEXT }, text);
        self.hits.push((r, act));
    }

    fn knob(&mut self, c: &mut Canvas, x: f32, y: f32, label: &str, id: &str, act: Act) {
        let small = Font::new(10);
        let Some(s) = self.logic.vals.shown(id) else { return };
        let cell = Rect::new(x, y, 64.0, 66.0);
        let lit = self.hover == Some(act);
        c.text_center(small, Rect::new(x, y, 64.0, 11.0), if lit { TEXT } else { DIM }, label);
        let (cx, cy, r) = (cell.cx(), y + 30.0, 15.0);
        c.fill_circle(cx, cy, r, TRACK);
        let start = 0.75 * std::f32::consts::PI;
        let sweep = 1.5 * std::f32::consts::PI;
        let n = s.norm.clamp(0.0, 1.0);
        c.arc(cx, cy, r - 1.5, start, sweep, 2.5, EDGE);
        c.arc(cx, cy, r - 1.5, start, sweep * n.max(0.004), 2.5, ACCENT);
        let a = start + sweep * n;
        c.line(cx + a.cos() * 3.0, cy + a.sin() * 3.0, cx + a.cos() * (r - 3.0), cy + a.sin() * (r - 3.0), 1.5, TEXT);
        c.text_center(small, Rect::new(x - 4.0, y + 49.0, 72.0, 12.0), DIM, &s.text);
        self.hits.push((cell, act));
    }

    fn draw(&mut self, c: &mut Canvas) {
        self.hits.clear();
        c.fill_rect(Rect::new(0.0, 0.0, W as f32, H as f32), BG);
        c.text(Font::new(17), 16.0, 12.0, TEXT, "EROS EQ");
        // The header: view, freeze, auto gain, output.
        self.chip(c, Rect::new(150.0, 12.0, 44.0, 22.0), "2D", !self.view3d, Act::View3d(false));
        self.chip(c, Rect::new(198.0, 12.0, 44.0, 22.0), "3D", self.view3d, Act::View3d(true));
        self.chip(c, Rect::new(254.0, 12.0, 64.0, 22.0), "Freeze", self.freeze, Act::Freeze);
        let auto = self.eq.auto_gain;
        self.chip(c, Rect::new(324.0, 12.0, 84.0, 22.0), "Auto gain", auto, Act::Auto);
        let natural = self.eq.phase == os_dsp::eq24::Phase::Natural;
        self.chip(c, Rect::new(414.0, 12.0, 112.0, 22.0), if natural { "Natural phase" } else { "Zero latency" }, natural, Act::Natural);
        if let Some(s) = self.logic.vals.shown("output") {
            c.text_right(Font::new(11), 880.0, 17.0, DIM, "Output");
            let r = Rect::new(888.0, 12.0, 98.0, 22.0);
            c.fill_rrect(r, 4.0, CARD);
            let n = s.norm.clamp(0.0, 1.0);
            c.fill_rrect(Rect::new(r.x, r.y, (r.w * n).max(3.0), r.h), 4.0, ACCENT.mix(CARD, 0.55));
            c.text_center(Font::new(11), r, TEXT, &s.text);
            self.hits.push((r, Act::Knob(Knob::Output)));
        }
        // The graph.
        let g = Rect::new(GX, GY, GW, GH);
        c.fill_rect(g, TRACK);
        c.push_clip(g);
        if self.view3d {
            self.draw_3d(c);
        } else {
            self.draw_2d(c);
        }
        c.pop_clip();
        c.stroke_rrect(g, 2.0, 1.0, EDGE);
        self.draw_panel(c);
    }

    fn grid(&self, c: &mut Canvas, with_db: bool) {
        let small = Font::new(10);
        for f in [20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0f32] {
            let x = Self::x_of(f);
            c.line(x, GY, x, GY + GH, 1.0, FAINT.mix(TRACK, 0.6));
            let label = if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") };
            c.text_center(small, Rect::new(x - 20.0, GY + GH - 14.0, 40.0, 12.0), DIM, &label);
        }
        if with_db {
            for db in (-24..=24).step_by(6) {
                let y = Self::y_of_db(db as f32);
                c.line(GX, y, GX + GW, y, 1.0, if db == 0 { FAINT } else { FAINT.mix(TRACK, 0.6) });
                c.text(small, GX + 4.0, y - 12.0, DIM, &format!("{db:+}"));
            }
        }
    }

    fn spectrum_polygon(&self, s: &[f32; spectrum::BANDS]) -> Vec<(f32, f32)> {
        let mut pts = vec![(GX, GY + GH)];
        pts.extend((0..spectrum::BANDS).map(|k| (GX + (k as f32 + 0.5) / spectrum::BANDS as f32 * GW, Self::y_of_level(s[k]))));
        pts.push((GX + GW, GY + GH));
        pts
    }

    fn draw_2d(&mut self, c: &mut Canvas) {
        self.grid(c, true);
        let pre = self.spectrum_polygon(&self.sm_pre);
        c.fill_polygon(&pre, PRE.mix(TRACK, 0.72));
        c.polyline(&pre[1..pre.len() - 1], 1.0, PRE.mix(TRACK, 0.3));
        let post = self.spectrum_polygon(&self.sm_post);
        c.fill_polygon(&post, ACCENT.mix(TRACK, 0.8));
        c.polyline(&post[1..post.len() - 1], 1.2, ACCENT.mix(TRACK, 0.35));
        for (f, v) in self.peaks() {
            let (x, y) = (Self::x_of(f), Self::y_of_level(v));
            c.fill_polygon(&[(x - 4.0, y - 9.0), (x + 4.0, y - 9.0), (x, y - 3.0)], TEXT);
            let label = if f >= 1000.0 { format!("{:.2}k", f / 1000.0) } else { format!("{f:.0}") };
            c.text_center(Font::new(10), Rect::new(x - 24.0, y - 22.0, 48.0, 12.0), TEXT, &label);
        }
        // The selected band's own curve, then the whole curve.
        if let Some(s) = self.selected.filter(|&s| self.eq.bands[s].on) {
            let pts: Vec<(f32, f32)> = (0..=240).map(|i| (GX + GW * i as f32 / 240.0, Self::y_of_db(self.eq.band_response_db(s, Self::freq_at(GX + GW * i as f32 / 240.0))))).collect();
            let mut poly = vec![(GX, Self::y_of_db(0.0))];
            poly.extend(pts.iter().copied());
            poly.push((GX + GW, Self::y_of_db(0.0)));
            c.fill_polygon(&poly, band_color(s).mix(TRACK, 0.78));
        }
        let curve: Vec<(f32, f32)> = (0..=320).map(|i| (GX + GW * i as f32 / 320.0, Self::y_of_db(self.eq.response_db(Self::freq_at(GX + GW * i as f32 / 320.0)).clamp(-DB, DB)))).collect();
        c.polyline(&curve, 2.0, Color::rgb(0xf4f6f8));
        for i in 0..BANDS {
            if !self.eq.bands[i].on {
                continue;
            }
            let (x, y) = self.node(i);
            let col = band_color(i);
            let sel = self.selected == Some(i);
            if self.eq.bands[i].dyn_range_db != 0.0 {
                c.stroke_circle(x, y, 11.0, 1.0, col.mix(TRACK, 0.3));
            }
            c.fill_circle(x, y, if sel { 8.0 } else { 6.5 }, col);
            if sel {
                c.stroke_circle(x, y, 11.5, 1.5, TEXT);
            }
            c.text_center(Font::new(9), Rect::new(x - 8.0, y - 6.0, 16.0, 12.0), BG, &(i + 1).to_string());
            if self.eq.solo == Some(i) {
                c.stroke_circle(x, y, 15.0, 1.5, ACCENT);
            }
        }
    }

    /// World point (frequency 0..1 across, level 0..1 up, time 0..1 back) to the screen.
    fn project(&self, fx: f32, lv: f32, tz: f32) -> (f32, f32, f32) {
        let (x, y, z) = ((fx - 0.5) * 1.7, lv * 0.62, tz * 1.1 - 0.55);
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let (x1, z1) = (x * cy + z * sy, -x * sy + z * cy);
        let (y2, z2) = (y * cp - z1 * sp, y * sp + z1 * cp);
        let s = 1.0 / (1.9 + z2 * 0.6);
        let k = 620.0;
        (GX + GW / 2.0 + x1 * s * k, GY + GH * 0.62 - (y2 - 0.22) * s * k, z2)
    }

    fn draw_3d(&mut self, c: &mut Canvas) {
        let small = Font::new(10);
        if self.history.is_empty() {
            c.text_center(Font::new(12), Rect::new(GX, GY, GW, GH), DIM, "Play audio through the EQ");
        }
        let n = self.history.len();
        for j in (0..n).rev() {
            let tz = j as f32 / (HIST - 1) as f32;
            let row = self.history[j];
            let pts: Vec<(f32, f32, f32)> = (0..HB).map(|k| {
                let lv = ((row[k].0 - SPEC_MIN) / (SPEC_MAX - SPEC_MIN)).clamp(0.0, 1.0);
                self.project(k as f32 / (HB - 1) as f32, lv, tz)
            }).collect();
            let base_l = self.project(0.0, 0.0, tz);
            let base_r = self.project(1.0, 0.0, tz);
            let mut poly: Vec<(f32, f32)> = vec![(base_l.0, base_l.1)];
            poly.extend(pts.iter().map(|p| (p.0, p.1)));
            poly.push((base_r.0, base_r.1));
            c.fill_polygon(&poly, TRACK);
            let fade = (tz * 0.75).min(0.75);
            for k in 1..HB {
                let w = 0.5 * (row[k].1 + row[k - 1].1);
                let col = MID_C.mix(SIDE_C, w.clamp(0.0, 1.0)).mix(TRACK, fade);
                c.line(pts[k - 1].0, pts[k - 1].1, pts[k].0, pts[k].1, 1.4, col);
            }
        }
        // The floor's front edge with its frequencies.
        let (a, b) = (self.project(0.0, 0.0, 0.0), self.project(1.0, 0.0, 0.0));
        c.line(a.0, a.1, b.0, b.1, 1.0, FAINT);
        for f in [50.0, 100.0, 500.0, 1000.0, 5000.0, 10000.0f32] {
            let p = self.project(spectrum::band_of(f) / spectrum::BANDS as f32, 0.0, 0.0);
            let label = if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") };
            c.text_center(small, Rect::new(p.0 - 20.0, p.1 + 4.0, 40.0, 12.0), DIM, &label);
        }
        c.text(small, GX + 8.0, GY + 8.0, DIM, "Level up, time into the picture. Blue: centre, orange: wide. Drag to turn, double-click to reset.");
    }

    fn draw_panel(&mut self, c: &mut Canvas) {
        let panel = Rect::new(GX, PY, GW, H as f32 - PY - 10.0);
        c.fill_rrect(panel, 6.0, PANEL);
        let Some(s) = self.selected else {
            c.text_center(Font::new(12), panel, DIM, "Double-click the graph to add a band (up to 24). Drag a point for frequency and gain, wheel for Q, right-click to remove.");
            return;
        };
        let (x0, y0) = (panel.x + 12.0, panel.y + 10.0);
        let col = band_color(s);
        c.fill_circle(x0 + 7.0, y0 + 11.0, 7.0, col);
        c.text(Font::new(14), x0 + 22.0, y0 + 3.0, TEXT, &format!("Band {}", s + 1));
        let on = self.on(s);
        self.chip(c, Rect::new(x0 + 100.0, y0, 76.0, 22.0), if on { "Enabled" } else { "Disabled" }, on, Act::On);
        let solo = self.eq.solo == Some(s);
        self.chip(c, Rect::new(x0 + 184.0, y0, 52.0, 22.0), "Solo", solo, Act::Solo);
        // The filter type.
        let kind = self.kind(s);
        for (i, k) in Kind::ALL.iter().enumerate() {
            self.chip(c, Rect::new(x0 + 260.0 + i as f32 * 86.0, y0, 82.0, 22.0), k.name(), *k == kind, Act::Kind(*k));
        }
        // The slope (cuts only) and the placement.
        let slope = self.plain(s, 5).round() as u8;
        let cut = is_cut(kind);
        c.text(Font::new(10), x0, y0 + 40.0, DIM, if cut { "Slope" } else { "Slope (cuts)" });
        for (i, v) in SLOPES.iter().enumerate() {
            let r = Rect::new(x0 + 72.0 + i as f32 * 54.0, y0 + 36.0, 50.0, 22.0);
            if cut {
                self.chip(c, r, &format!("{v}"), slope as usize == i, Act::Slope(i as u8));
            } else {
                c.fill_rrect(r, 4.0, CARD.mix(PANEL, 0.5));
                c.text_center(Font::new(11), r, FAINT, &format!("{v}"));
            }
        }
        let place = Place::ALL[(self.plain(s, 6).round() as usize).min(4)];
        c.text(Font::new(10), x0 + 530.0, y0 + 40.0, DIM, "Placement");
        for (i, p) in Place::ALL.iter().enumerate() {
            self.chip(c, Rect::new(x0 + 596.0 + i as f32 * 70.0, y0 + 36.0, 66.0, 22.0), p.name(), *p == place, Act::Place(*p));
        }
        // The knobs.
        let knobs: [(&str, Knob, usize); 6] = [("Frequency", Knob::Freq, 2), ("Gain", Knob::Gain, 3), ("Q", Knob::Q, 4), ("Dyn range", Knob::DynRange, 7), ("Dyn thresh", Knob::DynThresh, 8), ("Depth", Knob::Depth, 9)];
        for (i, (label, k, key)) in knobs.iter().enumerate() {
            let id = self.ids[s][*key].clone();
            self.knob(c, x0 + 40.0 + i as f32 * 150.0, y0 + 74.0, label, &id, Act::Knob(*k));
        }
        let hint = "Depth: a boost gets wider and further back, a cut moves to the sides. Dynamic: the gain moves when the band's level passes the threshold.";
        c.text(Font::new(10), x0, y0 + 146.0, FAINT, hint);
    }

    // ----- mouse

    fn at(&self, x: f32, y: f32) -> Option<Act> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    fn in_graph(x: f32, y: f32) -> bool {
        Rect::new(GX, GY, GW, GH).contains(x, y)
    }

    fn down(&mut self, x: f32, y: f32, right: bool, dbl: bool, _shift: bool) -> bool {
        self.mouse = (x, y);
        if let Some(act) = self.at(x, y) {
            return self.act(act, x, y, right, dbl);
        }
        if !Self::in_graph(x, y) {
            return false;
        }
        if self.view3d {
            if dbl {
                self.yaw = 0.35;
                self.pitch = 0.5;
            } else {
                self.drag = Drag::Rotate { x0: x, y0: y, yaw: self.yaw, pitch: self.pitch };
            }
            return true;
        }
        if let Some(band) = self.node_at(x, y) {
            self.selected = Some(band);
            if right {
                self.set_plain(band, 0, 0.0);
                self.selected = None;
            } else if dbl {
                self.set_plain(band, 3, 0.0);
            } else {
                let (nx, ny) = self.node(band);
                self.logic.begin(&self.ids[band][2]);
                self.logic.begin(&self.ids[band][3]);
                self.drag = Drag::Node { band, dx: nx - x, dy: ny - y };
            }
            return true;
        }
        if dbl && !right {
            return self.add_band(x, y);
        }
        self.selected.take().is_some()
    }

    /// A new band where the graph was double-clicked: the first free one.
    fn add_band(&mut self, x: f32, y: f32) -> bool {
        let Some(band) = (0..BANDS).find(|&i| !self.on(i)) else { return false };
        let f = Self::freq_at(x);
        let kind = if f < 35.0 { Kind::LowCut } else if f > 16000.0 { Kind::HighCut } else { Kind::Bell };
        self.set_plain(band, 1, Kind::ALL.iter().position(|k| *k == kind).unwrap_or(0) as f32);
        self.set_plain(band, 2, f);
        self.set_plain(band, 3, if has_gain(kind) { Self::db_at(y) } else { 0.0 });
        self.set_plain(band, 0, 1.0);
        self.selected = Some(band);
        self.sync_eq();
        true
    }

    fn act(&mut self, act: Act, x: f32, y: f32, right: bool, dbl: bool) -> bool {
        match act {
            Act::View3d(v) => self.view3d = v,
            Act::Freeze => self.freeze = !self.freeze,
            Act::Auto => {
                let on = !self.eq.auto_gain;
                self.set_global("auto_gain", if on { 1.0 } else { 0.0 });
            }
            Act::Natural => {
                let on = self.eq.phase != os_dsp::eq24::Phase::Natural;
                self.set_global("natural", if on { 1.0 } else { 0.0 });
            }
            Act::Solo => {
                if let Some(s) = self.selected {
                    let now = self.eq.solo == Some(s);
                    self.set_global("solo", if now { 0.0 } else { s as f32 + 1.0 });
                }
            }
            Act::On => {
                if let Some(s) = self.selected {
                    let on = self.on(s);
                    self.set_plain(s, 0, if on { 0.0 } else { 1.0 });
                }
            }
            Act::Kind(k) => {
                if let Some(s) = self.selected {
                    self.set_plain(s, 1, Kind::ALL.iter().position(|v| *v == k).unwrap_or(0) as f32);
                }
            }
            Act::Slope(i) => {
                if let Some(s) = self.selected {
                    self.set_plain(s, 5, f32::from(i));
                }
            }
            Act::Place(p) => {
                if let Some(s) = self.selected {
                    self.set_plain(s, 6, Place::ALL.iter().position(|v| *v == p).unwrap_or(0) as f32);
                }
            }
            Act::Knob(k) => {
                let id = match (k, self.selected) {
                    (Knob::Output, _) => "output".to_string(),
                    (k, Some(s)) => self.ids[s][KEYS.iter().position(|n| *n == k.id()).unwrap_or(2)].clone(),
                    _ => return false,
                };
                let n = self.logic.vals.norm(&id).unwrap_or(0.0);
                if dbl {
                    let d = self.logic.default_of(&id);
                    self.logic.edit(&id, d);
                } else if !right {
                    self.logic.begin(&id);
                    self.drag = Drag::Knob { id, y0: y, n0: n };
                }
                let _ = x;
            }
        }
        self.sync_eq();
        true
    }

    fn moved(&mut self, x: f32, y: f32, shift: bool) -> bool {
        self.mouse = (x, y);
        match self.drag.clone() {
            Drag::Node { band, dx, dy } => {
                let kind = self.kind(band);
                let f = Self::freq_at(x + dx).clamp(10.0, 30000.0);
                let (fid, gid) = (self.ids[band][2].clone(), self.ids[band][3].clone());
                if let Some(n) = self.logic.vals.to_norm(&fid, f) {
                    self.logic.set(&fid, n);
                }
                if has_gain(kind)
                    && let Some(n) = self.logic.vals.to_norm(&gid, Self::db_at(y + dy))
                {
                    self.logic.set(&gid, n);
                }
                self.sync_eq();
                true
            }
            Drag::Knob { id, y0, n0 } => {
                self.logic.set(&id, dragged(n0, y0 - y, shift));
                self.sync_eq();
                true
            }
            Drag::Rotate { x0, y0, yaw, pitch } => {
                self.yaw = (yaw + (x - x0) * 0.008).clamp(-1.3, 1.3);
                self.pitch = (pitch + (y - y0) * 0.006).clamp(0.05, 1.3);
                true
            }
            Drag::None => {
                let now = self.at(x, y);
                std::mem::replace(&mut self.hover, now) != now
            }
        }
    }

    fn up(&mut self) -> bool {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Node { band, .. } => {
                self.logic.end(&self.ids[band][2]);
                self.logic.end(&self.ids[band][3]);
                true
            }
            Drag::Knob { id, .. } => {
                self.logic.end(&id);
                true
            }
            Drag::Rotate { .. } => true,
            Drag::None => false,
        }
    }

    fn wheel(&mut self, x: f32, y: f32, notches: f32) -> bool {
        if self.view3d || !Self::in_graph(x, y) {
            return false;
        }
        let Some(band) = self.node_at(x, y) else { return false };
        self.selected = Some(band);
        let q = (self.plain(band, 4) * 1.12f32.powf(notches)).clamp(0.1, 40.0);
        self.set_plain(band, 4, q);
        self.sync_eq();
        true
    }
}

impl App for EqUi {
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
            Event::Wheel { x, y, notches, .. } => self.wheel(x, y, notches),
            Event::Leave => {
                if self.drag == Drag::None {
                    return std::mem::take(&mut self.hover).is_some();
                }
                false
            }
        }
    }

    fn tick(&mut self) -> bool {
        self.logic.settle();
        self.sync_eq();
        self.analyse();
        true
    }
}

/// The editor of an Eros EQ instance.
pub fn new(params: Arc<EqParams>, shared: Arc<Shared>) -> AppEditor {
    AppEditor::new((W, H), Arc::new(move |ctx| Box::new(EqUi::new(params.clone(), shared.clone(), Some(ctx)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui() -> EqUi {
        EqUi::new(Arc::new(EqParams::default()), Arc::new(Shared::new()), None)
    }

    fn click(u: &mut EqUi, x: f32, y: f32, right: bool, dbl: bool) {
        u.event(&Event::Down { x, y, right, dbl, shift: false });
        u.event(&Event::Up);
    }

    fn feed(shared: &Shared, f: f32, width: bool, secs: f32) {
        let n = (48000.0 * secs) as usize;
        let l: Vec<f32> = (0..n).map(|i| 0.4 * (std::f32::consts::TAU * f * i as f32 / 48000.0).sin()).collect();
        let r: Vec<f32> = if width { l.iter().map(|v| -v).collect() } else { l.clone() };
        for ring in [&shared.pre[0], &shared.post[0]] {
            ring.push(&l);
        }
        for ring in [&shared.pre[1], &shared.post[1]] {
            ring.push(&r);
        }
    }

    #[test]
    fn a_double_click_adds_a_bell_where_it_was_clicked() {
        let mut u = ui();
        let (x, y) = (EqUi::x_of(1000.0), EqUi::y_of_db(6.0));
        click(&mut u, x, y, false, true);
        assert!(u.on(0) && u.selected == Some(0));
        assert_eq!(u.kind(0), Kind::Bell);
        assert!((u.plain(0, 2) / 1000.0 - 1.0).abs() < 0.02, "{}", u.plain(0, 2));
        assert!((u.plain(0, 3) - 6.0).abs() < 0.3, "{}", u.plain(0, 3));
        assert!((u.eq.response_db(1000.0) - 6.0).abs() < 0.5, "the curve follows: {}", u.eq.response_db(1000.0));
        // The far edges add cuts.
        click(&mut u, EqUi::x_of(20.0) + 1.0, y, false, true);
        assert_eq!(u.kind(1), Kind::LowCut);
        click(&mut u, EqUi::x_of(20000.0) - 1.0, y, false, true);
        assert_eq!(u.kind(2), Kind::HighCut);
    }

    #[test]
    fn dragging_a_point_moves_its_frequency_and_gain() {
        let mut u = ui();
        click(&mut u, EqUi::x_of(1000.0), EqUi::y_of_db(0.0), false, true);
        let (nx, ny) = u.node(0);
        u.event(&Event::Down { x: nx, y: ny, right: false, dbl: false, shift: false });
        u.event(&Event::Move { x: EqUi::x_of(4000.0), y: EqUi::y_of_db(-9.0), shift: false });
        u.event(&Event::Up);
        assert!((u.plain(0, 2) / 4000.0 - 1.0).abs() < 0.05, "{}", u.plain(0, 2));
        assert!((u.plain(0, 3) + 9.0).abs() < 0.5, "{}", u.plain(0, 3));
        assert!(u.drag == Drag::None);
    }

    #[test]
    fn the_wheel_changes_q_and_right_click_removes() {
        let mut u = ui();
        click(&mut u, EqUi::x_of(500.0), EqUi::y_of_db(3.0), false, true);
        let (nx, ny) = u.node(0);
        let q0 = u.plain(0, 4);
        u.event(&Event::Wheel { x: nx, y: ny, notches: 3.0, shift: false });
        assert!(u.plain(0, 4) > q0 * 1.3, "{} -> {}", q0, u.plain(0, 4));
        u.event(&Event::Wheel { x: nx, y: ny, notches: -6.0, shift: false });
        assert!(u.plain(0, 4) < q0);
        click(&mut u, nx, ny, true, false);
        assert!(!u.on(0) && u.selected.is_none());
    }

    #[test]
    fn the_panel_sets_the_type_slope_placement_and_knobs() {
        let mut u = ui();
        click(&mut u, EqUi::x_of(1000.0), EqUi::y_of_db(0.0), false, true);
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        u.paint(&mut c);
        let rect = |u: &EqUi, a: Act| u.hits.iter().find(|(_, x)| *x == a).map(|(r, _)| *r).unwrap_or_else(|| panic!("no {a:?}"));
        let r = rect(&u, Act::Kind(Kind::LowCut));
        click(&mut u, r.cx(), r.cy(), false, false);
        assert_eq!(u.kind(0), Kind::LowCut);
        u.paint(&mut c);
        let r = rect(&u, Act::Slope(7));
        click(&mut u, r.cx(), r.cy(), false, false);
        assert_eq!(u.plain(0, 5) as u8, 7);
        assert!((u.eq.band_response_db(0, 500.0) + 96.0).abs() < 12.0 || u.eq.band_response_db(0, 1.0) < -60.0);
        let r = rect(&u, Act::Place(Place::Mid));
        click(&mut u, r.cx(), r.cy(), false, false);
        assert_eq!(u.plain(0, 6) as u8, 3);
        // A knob drag: Depth up.
        u.paint(&mut c);
        let r = rect(&u, Act::Knob(Knob::Depth));
        u.event(&Event::Down { x: r.cx(), y: r.cy(), right: false, dbl: false, shift: false });
        u.event(&Event::Move { x: r.cx(), y: r.cy() - 60.0, shift: false });
        u.event(&Event::Up);
        assert!(u.plain(0, 9) > 0.3, "{}", u.plain(0, 9));
        // Solo and Auto gain.
        u.paint(&mut c);
        let r = rect(&u, Act::Solo);
        click(&mut u, r.cx(), r.cy(), false, false);
        assert_eq!(u.eq.solo, Some(0));
        let r = rect(&u, Act::Auto);
        click(&mut u, r.cx(), r.cy(), false, false);
        assert!(u.eq.auto_gain);
        let r = rect(&u, Act::Natural);
        click(&mut u, r.cx(), r.cy(), false, false);
        assert_eq!(u.eq.phase, os_dsp::eq24::Phase::Natural);
    }

    #[test]
    fn the_analyser_follows_the_audio_and_sees_width() {
        let mut u = ui();
        feed(&u.shared, 1000.0, false, 0.3);
        u.analyse();
        let peak = u.sm_post.iter().copied().enumerate().fold((0, -200.0f32), |m, (i, v)| if v > m.1 { (i, v) } else { m });
        assert!((peak.0 as f32 + 0.5 - spectrum::band_of(1000.0)).abs() < 2.5, "{}", peak.0);
        assert!(peak.1 > -12.0 && peak.1 < -5.0, "{}", peak.1);
        assert!(u.sm_width[peak.0] < 0.2, "mono: {}", u.sm_width[peak.0]);
        for _ in 0..20 {
            feed(&u.shared, 1000.0, true, 0.3);
            u.analyse();
        }
        assert!(u.sm_width[peak.0] > 0.8, "side only: {}", u.sm_width[peak.0]);
        assert!(!u.peaks().is_empty());
        u.freeze = true;
        let keep = u.sm_post;
        feed(&u.shared, 200.0, false, 0.3);
        u.analyse();
        assert_eq!(u.sm_post, keep, "frozen");
    }

    #[test]
    fn the_pictures_draw_in_2d_and_3d() {
        let mut u = ui();
        for (f, g) in [(60.0, -6.0), (250.0, 4.0), (1200.0, 7.0), (6000.0, -4.0)] {
            click(&mut u, EqUi::x_of(f), EqUi::y_of_db(g), false, true);
        }
        u.selected = Some(2);
        // A dynamic, deep band.
        u.set_plain(2, 7, -8.0);
        u.set_plain(2, 9, 0.6);
        let noise: Vec<f32> = (0..20000).map(|i| ((i as f32 * 12.9898).sin() * 43758.547).fract() * 0.2).collect();
        for k in 0..60 {
            let off = k * 37;
            let l: Vec<f32> = noise.iter().cycle().skip(off).take(4096).copied().collect();
            let r: Vec<f32> = l.iter().enumerate().map(|(i, v)| v * (0.5 + 0.5 * ((i + k) as f32 * 0.01).sin())).collect();
            u.shared.pre[0].push(&l);
            u.shared.pre[1].push(&r);
            u.shared.post[0].push(&l);
            u.shared.post[1].push(&r);
            u.view3d = true;
            u.analyse();
        }
        let mut c = Canvas::new(W, H, 1.0).unwrap();
        u.view3d = false;
        u.paint(&mut c);
        if let Ok(dir) = std::env::var("EROS_EQ_SHOTS") {
            c.pixmap.save_png(std::path::Path::new(&dir).join("eq2d.png")).unwrap();
        }
        u.view3d = true;
        u.paint(&mut c);
        if let Ok(dir) = std::env::var("EROS_EQ_SHOTS") {
            c.pixmap.save_png(std::path::Path::new(&dir).join("eq3d.png")).unwrap();
        }
        assert!(u.history.len() > 10);
        // Dragging the 3D picture turns it; a double-click puts it back.
        let (y0, p0) = (u.yaw, u.pitch);
        u.event(&Event::Down { x: 400.0, y: 200.0, right: false, dbl: false, shift: false });
        u.event(&Event::Move { x: 460.0, y: 230.0, shift: false });
        u.event(&Event::Up);
        assert!(u.yaw > y0 && u.pitch > p0);
        click(&mut u, 400.0, 200.0, false, true);
        assert_eq!((u.yaw, u.pitch), (0.35, 0.5));
    }
}
