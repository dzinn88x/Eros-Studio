// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros Wave window (see `crate::wave_ui`): toolbar, time ruler, wave and spectrogram with the note ruler, the
//! mini-map and the status line.

use os_ui::kit::lemon as lk;
use os_ui::{Color, Font, Rect};

use super::strum::label;
use super::{FrameInfo, Look};
use crate::app::{Action, State, Ui, Win};
use crate::icons::{self, Icon};
use crate::wave_ui::{Mode, Op, WaveAct};
use os_dsp::wave::beat_markers;

pub const W: f32 = 780.0;
pub const H: f32 = 506.0;
pub const SIZE: (f32, f32) = (W, H);
const LEFT: f32 = 52.0;
const PLOT_Y: f32 = 124.0;
const PLOT_B: f32 = H - 76.0;
const MINI_Y: f32 = H - 70.0;
const MINI_H: f32 = 30.0;

pub fn rect(s: &State) -> Rect {
    Rect::new(s.wave.pos.0, s.wave.pos.1, W, H)
}

pub fn bounds(s: &State) -> Rect {
    rect(s).outset(1.0)
}

/// The plot (wave and spectrogram together), in the screen's coordinates.
pub fn plot(s: &State) -> Rect {
    let w = rect(s);
    Rect::new(w.x + LEFT, w.y + PLOT_Y, W - LEFT - 8.0, PLOT_B - PLOT_Y)
}

/// The wave's part of the plot and the spectrogram's (empty when the mode has none).
pub fn parts(s: &State) -> (Rect, Rect) {
    let p = plot(s);
    let none = Rect::new(p.x, p.y, p.w, 0.0);
    match s.wave.mode {
        Mode::Wave => (p, none),
        Mode::Spec => (none, p),
        Mode::Both => {
            let h = (p.h * 0.38).round();
            (Rect::new(p.x, p.y, p.w, h), Rect::new(p.x, p.y + h + 2.0, p.w, p.h - h - 2.0))
        }
    }
}

/// The spectrogram's size in pixels: one column per pixel of the plot, one row per pixel of its height.
pub fn spec_size(s: &State) -> (usize, usize) {
    let r = Rect::new(0.0, 0.0, W - LEFT - 8.0, (PLOT_B - PLOT_Y) * if s.wave.mode == Mode::Both { 0.62 } else { 1.0 });
    (r.w as usize, (r.h as usize).saturating_sub(if s.wave.mode == Mode::Both { 2 } else { 0 }))
}

fn mini(s: &State) -> Rect {
    let w = rect(s);
    Rect::new(w.x + LEFT, w.y + MINI_Y, W - LEFT - 8.0, MINI_H)
}

/// The frame under screen x `x` (held inside the sound's view).
pub fn frame_at(s: &State, x: f32) -> usize {
    let p = plot(s);
    let (a, b) = s.wave.view;
    let f = ((x - p.x) / p.w.max(1.0)).clamp(0.0, 1.0);
    (a as f64 + f64::from(f) * (b - a) as f64) as usize
}

/// The frame under screen x `x` of the mini-map.
pub fn mini_frame(s: &State, x: f32) -> usize {
    let m = mini(s);
    (((x - m.x) / m.w.max(1.0)).clamp(0.0, 1.0) as f64 * s.wave.frames() as f64) as usize
}

/// The frequency under screen y `y`, when it is in the spectrogram.
pub fn hz_at(s: &State, y: f32) -> Option<f32> {
    let (_, sp) = parts(s);
    (sp.h > 0.0 && y >= sp.y && y <= sp.bottom()).then(|| hz_in(&sp, y))
}

/// The same with `y` held inside the spectrogram (a drag that leaves it).
pub fn hz_at_clamped(s: &State, y: f32) -> Option<f32> {
    let (_, sp) = parts(s);
    (sp.h > 0.0).then(|| hz_in(&sp, y.clamp(sp.y, sp.bottom())))
}

fn hz_in(sp: &Rect, y: f32) -> f32 {
    let row = (y - sp.y) / sp.h * 1000.0;
    os_dsp::wave::row_hz(row.clamp(0.0, 999.0) as usize, 1000)
}

fn y_of_hz(sp: &Rect, hz: f32) -> f32 {
    sp.y + os_dsp::wave::hz_row(hz, 1000) / 1000.0 * sp.h
}

pub fn paint(ui: &mut Ui, s: &State, _f: &FrameInfo) {
    let t = ui.t;
    let win = rect(s);
    let (x0, y0) = (win.x, win.y);
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::new(x0 + x, y0 + y, w, h);
    let lemon = super::lemon(ui);
    let (bg, line) = (t.s(0x2f3335), t.s(0x16191a));
    if lemon {
        lk::outlined(ui.c, win, lk::r_panel(t), line, bg);
    } else {
        ui.c.fill_rect(win, line);
        ui.c.fill_rect(win.inset(1.0), bg);
    }
    ui.hit(win, Action::Swallow, "");
    ui.hit(at(1.0, 1.0, W - 30.0, 26.0), Action::WinDrag(Win::Wave), "");
    let (small, big) = (Font::new(13), Font::new(17));
    let w = &s.wave;
    label(ui, big, x0 + 8.0, y0 + 15.0, -1, t.text, &format!("EROS WAVE - {}", if w.name.is_empty() { "no sound" } else { &w.name }));
    let close = at(W - 20.0, 10.0, 10.0, 10.0);
    let hov = ui.hit(close.outset(4.0), Action::CloseWin(Win::Wave), "Close");
    icons::draw(ui.c, Icon::Close, close.outset(1.0), if hov { t.tx(0xffffff) } else { t.glyph });

    let button = |ui: &mut Ui, r: Rect, text: &str, act: WaveAct, on: bool, enabled: bool, hint: &'static str| {
        let hov = enabled && ui.hit(r, Action::Wave(act), hint);
        super::button_face(ui, r, if on { Look::On } else if hov { Look::Hover } else { Look::Off });
        let ink = if !enabled { t.text_faint } else if hov || on { t.tx(0xffffff) } else { t.text };
        label(ui, Font::new(12), r.cx(), r.cy(), 0, ink, text);
    };
    // Row 1: the view, history, playing, applying.
    let mut x = 8.0;
    for (m, name, hint) in [(Mode::Wave, "Wave", "Only the wave"), (Mode::Spec, "Spectrum", "Only the spectrogram"), (Mode::Both, "Both", "The wave over the spectrogram")] {
        button(ui, at(x, 32.0, 66.0, 20.0), name, WaveAct::View(m), w.mode == m, true, hint);
        x += 68.0;
    }
    x += 10.0;
    button(ui, at(x, 32.0, 54.0, 20.0), "Undo", WaveAct::Undo, false, !w.undo.is_empty(), "Undo the last edit");
    button(ui, at(x + 56.0, 32.0, 54.0, 20.0), "Redo", WaveAct::Redo, false, !w.redo.is_empty(), "Redo");
    button(ui, at(x + 122.0, 32.0, 54.0, 20.0), "Play", WaveAct::Play, false, w.buf.is_some(), "Play the selection, or all of it");
    button(ui, at(x + 182.0, 32.0, 54.0, 20.0), "Take", WaveAct::LoadTake, false, !w.job.is_some(), "Open the newest recording of the Recorded folder");
    button(ui, at(W - 322.0, 32.0, 150.0, 20.0), "Apply to channel", WaveAct::Apply, false, w.channel.is_some() && w.buf.is_some(), "Save the sound as a new file and load it into the channel (one undo step)");
    button(ui, at(W - 166.0, 32.0, 158.0, 20.0), "Send to new channel", WaveAct::NewChannel, false, w.buf.is_some(), "Save the sound as a new file in a new audio clip channel");
    // Row 2: the edits.
    for (i, op) in Op::ALL.into_iter().enumerate() {
        button(ui, at(8.0 + 77.0 * i as f32, 56.0, 74.0, 20.0), op.label(), WaveAct::Op(op), false, w.buf.is_some(), op.hint());
    }

    // Row 3: noise, stretch, pitch, and what goes to the rest of Eros Studio. A running job leaves only Cancel.
    let busy = w.job.is_some();
    let has = w.buf.is_some();
    let step = |ui: &mut Ui, x: f32, text: &str, minus: WaveAct, plus: WaveAct| {
        button(ui, at(x, 80.0, 18.0, 20.0), "-", minus, false, has && !busy, "Less");
        label(ui, Font::new(11), x + 18.0 + 22.0, y0 + 90.0, 0, t.text, text);
        button(ui, at(x + 62.0, 80.0, 18.0, 20.0), "+", plus, false, has && !busy, "More");
    };
    if let Some(j) = &w.job {
        button(ui, at(8.0, 80.0, 150.0, 20.0), &format!("Cancel {}", j.kind.label()), WaveAct::Cancel, true, true, "Stop the job; the sound stays as it was");
    } else {
        button(ui, at(8.0, 80.0, 70.0, 20.0), "Profile", WaveAct::Profile, w.noise.is_some(), has, "Learn the background noise from the selection (a stretch of only noise)");
        button(ui, at(80.0, 80.0, 70.0, 20.0), "Denoise", WaveAct::Denoise, false, has && w.noise.is_some(), "Remove the learned noise from the selection (or all), on its own thread");
    }
    step(ui, 158.0, &format!("{:.0} dB", w.reduction_db()), WaveAct::DenoiseDb(-1), WaveAct::DenoiseDb(1));
    button(ui, at(244.0, 80.0, 60.0, 20.0), "Stretch", WaveAct::Stretch, false, has && !busy, "Change the length of the selection (or all) by the ratio, keeping its pitch");
    step(ui, 306.0, &format!("x{:.2}", w.stretch_ratio()), WaveAct::Ratio(-1), WaveAct::Ratio(1));
    button(ui, at(392.0, 80.0, 50.0, 20.0), "Pitch", WaveAct::Pitch, false, has && !busy, "Shift the pitch of the selection (or all) by the semitones, keeping its length");
    step(ui, 444.0, &format!("{:+.1}", w.semis), WaveAct::Semis(-1), WaveAct::Semis(1));
    button(ui, at(530.0, 80.0, 62.0, 20.0), "Formants", WaveAct::Formants, !w.formants_off, has && !busy, "On: the colour of a voice stays where it was while the pitch moves");
    button(ui, at(596.0, 80.0, 44.0, 20.0), "Beats", WaveAct::Beats, w.beats, has, "Show the project's beats on the ruler");
    button(ui, at(644.0, 80.0, 62.0, 20.0), "To Synth", WaveAct::ToSynth, false, has && !busy, "Make an Eros Synth channel that sounds like the selection (or all)");
    button(ui, at(710.0, 80.0, 62.0, 20.0), "To List", WaveAct::ToPlaylist, false, has && !busy, "Put the selection (or all) on the Playlist as a clip");

    let (wp, sp) = parts(s);
    let p = plot(s);
    ui.c.fill_rect(p, t.s(0x0e1015));
    let (a, b) = w.view;
    let rate = f64::from(w.rate());
    // The time ruler.
    let ruler = Rect::new(p.x, p.y - 14.0, p.w, 13.0);
    let secs = (b.saturating_sub(a)) as f64 / rate;
    let step = [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0].into_iter().find(|st| secs / st < 14.0).unwrap_or(600.0);
    let first = (a as f64 / rate / step).ceil() * step;
    let mut tm = first;
    while tm * rate < b as f64 {
        let x = p.x + ((tm * rate - a as f64) / (b - a).max(1) as f64) as f32 * p.w;
        ui.c.fill_rect(Rect::new(x.round(), ruler.y + 8.0, 1.0, 5.0), t.text_dim);
        label(ui, Font::new(10), x + 3.0, ruler.y + 6.0, -1, t.text_dim, &format!("{tm:.2}s"));
        tm += step;
    }
    if w.beats && b > a {
        let bpm = s.session.tempo() as f32;
        for (f, bar) in beat_markers(w.rate(), bpm, 0, w.frames(), 4) {
            if f < a || f > b {
                continue;
            }
            let x = p.x + ((f - a) as f64 / (b - a) as f64) as f32 * p.w;
            ui.c.fill_rect(Rect::new(x.round(), p.y, 1.0, p.h), if bar { Color::rgb(0xffffff).with_alpha(70) } else { Color::rgb(0xffffff).with_alpha(26) });
        }
    }
    // The wave.
    if wp.h > 0.0 {
        ui.hit(wp, Action::Wave(WaveAct::Plot), "Drag to select; the wheel zooms");
        let mid = wp.cy();
        ui.c.fill_rect(Rect::new(wp.x, mid, wp.w, 1.0), t.s(0x2a2f36));
        if let Some(buf) = &w.buf {
            let cols = wp.w as usize;
            let per = (b - a) as f64 / cols.max(1) as f64;
            let ink = Color::rgb(0xd9_26_82);
            for c in 0..cols {
                let (f0, f1) = ((a as f64 + per * c as f64) as usize, ((a as f64 + per * (c + 1) as f64) as usize).max(a + 1));
                let stride = ((f1 - f0) / 48).max(1);
                let (mut lo, mut hi) = (0.0f32, 0.0f32);
                let mut f = f0;
                while f < f1.min(buf.frames()) {
                    let v = 0.5 * (buf.left[f] + buf.right[f]);
                    lo = lo.min(v);
                    hi = hi.max(v);
                    f += stride;
                }
                let (ya, yb) = (mid - hi.min(1.0) * wp.h / 2.0, mid - lo.max(-1.0) * wp.h / 2.0);
                ui.c.fill_rect(Rect::new(wp.x + c as f32, ya, 1.0, (yb - ya).max(1.0)), ink);
            }
        }
    }
    // The spectrogram and its rulers.
    if sp.h > 0.0 {
        ui.hit(sp, Action::Wave(WaveAct::Plot), "Drag a rectangle: time and frequency; the wheel zooms");
        if let Some(c) = &w.spec {
            ui.c.image(sp, c.w, c.h, &c.px);
        }
        for note in (12..120).step_by(12) {
            let hz = 440.0 * 2f32.powf((note as f32 - 69.0) / 12.0);
            if !(os_dsp::wave::F_LOW..=os_dsp::wave::F_HIGH).contains(&hz) {
                continue;
            }
            let y = y_of_hz(&sp, hz);
            ui.c.fill_rect(Rect::new(sp.x, y.round(), sp.w, 1.0), Color::rgb(0xffffff).with_alpha(28));
            label(ui, Font::new(10), sp.x - 4.0, y, 1, t.text_dim, &os_dsp::pitch::note_name(note));
        }
        for hz in [100.0f32, 1000.0, 10000.0] {
            let y = y_of_hz(&sp, hz);
            label(ui, Font::new(10), sp.x - 4.0, y + 9.0, 1, t.text_faint, &if hz >= 1000.0 { format!("{}k", hz / 1000.0) } else { format!("{hz}") });
        }
    }
    // The selection.
    if let Some(sel) = w.sel.filter(|x| x.b > x.a && b > a) {
        let to_x = |f: usize| p.x + ((f.clamp(a, b) - a) as f64 / (b - a) as f64) as f32 * p.w;
        let (xa, xb) = (to_x(sel.a), to_x(sel.b));
        let tint = Color::rgb(0xff2e4c).with_alpha(60);
        if wp.h > 0.0 {
            ui.c.fill_rect(Rect::new(xa, wp.y, (xb - xa).max(1.0), wp.h), tint);
        }
        if sp.h > 0.0 {
            let (ya, yb) = match sel.hz {
                Some((f0, f1)) => (y_of_hz(&sp, f1), y_of_hz(&sp, f0)),
                None => (sp.y, sp.bottom()),
            };
            let r = Rect::new(xa, ya, (xb - xa).max(1.0), (yb - ya).max(1.0));
            ui.c.fill_rect(r, tint);
            ui.c.stroke_rrect(r, 0.0, 1.0, Color::rgb(0xff2e4c));
        }
    }
    // The mini-map: the whole sound, the view framed.
    let m = mini(s);
    ui.hit(m, Action::Wave(WaveAct::Mini), "Click to move the view");
    ui.c.fill_rect(m, t.s(0x16191a));
    if let Some(buf) = &w.buf {
        let n = buf.frames().max(1);
        let cols = m.w as usize;
        for c in 0..cols {
            let (f0, f1) = (c * n / cols, ((c + 1) * n / cols).max(c * n / cols + 1));
            let stride = ((f1 - f0) / 24).max(1);
            let mut peak = 0.0f32;
            let mut f = f0;
            while f < f1.min(n) {
                peak = peak.max(buf.left[f].abs().max(buf.right[f].abs()));
                f += stride;
            }
            let h = (peak.min(1.0) * m.h).max(1.0);
            ui.c.fill_rect(Rect::new(m.x + c as f32, m.cy() - h / 2.0, 1.0, h), t.s(0x7c4dff));
        }
        let (xa, xb) = (m.x + a as f32 / n as f32 * m.w, m.x + b as f32 / n as f32 * m.w);
        ui.c.stroke_rrect(Rect::new(xa, m.y, (xb - xa).max(2.0), m.h), 0.0, 1.0, Color::rgb(0xffffff));
    }
    ui.c.push_clip(at(8.0, H - 24.0, W - 16.0, 18.0));
    label(ui, small, x0 + 10.0, y0 + H - 15.0, -1, t.text_dim, &w.status);
    ui.c.pop_clip();
}
