// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Eros Craft window (see `crate::craft_ui`): the settings, the chord blocks, a row for each layer and Apply.

use os_craft::{Layer, Scale};
use os_ui::kit::lemon as lk;
use os_ui::{Font, Rect};

use super::strum::label;
use super::{FrameInfo, Look};
use crate::app::{Action, State, Ui, Win};
use crate::craft_ui::CraftAct;
use crate::icons::{self, Icon};

pub const W: f32 = 660.0;
pub const H: f32 = 456.0;
pub const SIZE: (f32, f32) = (W, H);

pub fn rect(s: &State) -> Rect {
    Rect::new(s.craft.pos.0, s.craft.pos.1, W, H)
}

pub fn bounds(s: &State) -> Rect {
    rect(s).outset(1.0)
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
    ui.hit(at(1.0, 1.0, W - 30.0, 26.0), Action::WinDrag(Win::Craft), "");
    let (small, mid, big) = (Font::new(12), Font::new(14), Font::new(17));
    let c = &s.craft;
    label(ui, big, x0 + 8.0, y0 + 15.0, -1, t.text, "EROS CRAFT");
    let close = at(W - 20.0, 10.0, 10.0, 10.0);
    let hov = ui.hit(close.outset(4.0), Action::CloseWin(Win::Craft), "Close");
    icons::draw(ui.c, Icon::Close, close.outset(1.0), if hov { t.tx(0xffffff) } else { t.glyph });

    let button = |ui: &mut Ui, r: Rect, text: &str, act: CraftAct, on: bool, hint: &'static str| {
        let hov = ui.hit(r, Action::Craft(act), hint);
        super::button_face(ui, r, if on { Look::On } else if hov { Look::Hover } else { Look::Off });
        label(ui, small, r.cx(), r.cy(), 0, if hov || on { t.tx(0xffffff) } else { t.text }, text);
    };
    // A value with an arrow on each side.
    let cycler = |ui: &mut Ui, r: Rect, text: &str, prev: CraftAct, next: CraftAct, hint: &'static str| {
        let (l, rr) = (Rect::new(r.x, r.y, 20.0, r.h), Rect::new(r.right() - 20.0, r.y, 20.0, r.h));
        ui.c.fill_rect(r, t.s(0x192227));
        for (b, a, glyph) in [(l, prev, "<"), (rr, next, ">")] {
            let hov = ui.hit(b, Action::Craft(a), hint);
            label(ui, mid, b.cx(), b.cy(), 0, if hov { t.tx(0xffffff) } else { t.glyph }, glyph);
        }
        label(ui, small, r.cx(), r.cy(), 0, t.text, text);
    };

    // The settings: four columns, two rows.
    let col = |i: f32| 12.0 + i * 158.0;
    let cap = |ui: &mut Ui, x: f32, y: f32, text: &str| label(ui, small, x0 + x, y0 + y, -1, t.text_faint, text);
    let scale = c.scale.map_or("Auto".to_string(), |s: Scale| s.name().to_string());
    let bpm = c.bpm.map_or_else(|| c.idea.as_ref().map_or("Auto".to_string(), |i| format!("{} (auto)", i.bpm.round())), |b| format!("{}", b.round()));
    let cells: [(f32, f32, &str, String, CraftAct, CraftAct, &'static str); 7] = [
        (col(0.0), 40.0, "Genre", c.genre.name().into(), CraftAct::Genre(-1), CraftAct::Genre(1), "Genre"),
        (col(1.0), 40.0, "Emotion", c.emotion.name().into(), CraftAct::Emotion(-1), CraftAct::Emotion(1), "Emotion"),
        (col(2.0), 40.0, "Scale", scale, CraftAct::Scale(-1), CraftAct::Scale(1), "Scale (Auto: the emotion and the genre pick one)"),
        (col(3.0), 40.0, "Chords", c.complexity.name().into(), CraftAct::Complexity(-1), CraftAct::Complexity(1), "How rich the chords are"),
        (col(0.0), 86.0, "Key", os_craft::note_name(c.tonic).into(), CraftAct::Tonic(-1), CraftAct::Tonic(1), "The tonic"),
        (col(1.0), 86.0, "Bars", c.bars.to_string(), CraftAct::Bars(-1), CraftAct::Bars(1), "Length in bars"),
        (col(2.0), 86.0, "Tempo", bpm, CraftAct::Bpm(-5), CraftAct::Bpm(5), "Tempo in bpm (steps of 5; Generate gives Auto back its say)"),
    ];
    for (x, y, name, value, prev, next, hint) in cells {
        cap(ui, x, y, name);
        cycler(ui, at(x, y + 10.0, 150.0, 24.0), &value, prev, next, hint);
    }
    button(ui, at(col(3.0), 96.0, 150.0, 24.0), "Generate", CraftAct::Generate, false, "A new idea (the locked layers stay)");

    // The progression, as blocks as wide as the chords last.
    cap(ui, 12.0, 140.0, "Progression");
    let span = W - 24.0;
    if let Some(idea) = &c.idea {
        let bars = f32::from(idea.settings.bars.max(1));
        for ch in &idea.chords {
            let r = at(12.0 + f32::from(ch.start_bar) / bars * span, 150.0, f32::from(ch.bars) / bars * span - 2.0, 40.0);
            ui.c.fill_rect(r, t.s(0x192227));
            ui.c.push_clip(r);
            label(ui, mid, r.x + 6.0, r.y + 13.0, -1, t.text, &ch.name);
            label(ui, small, r.x + 6.0, r.y + 29.0, -1, t.text_faint, &ch.roman);
            ui.c.pop_clip();
        }
    }

    // A row for each layer.
    let names = ["Chords", "Melody", "Bass", "Drums"];
    for (i, name) in names.iter().enumerate() {
        let y = 204.0 + i as f32 * 34.0;
        let n = c.idea.as_ref().map_or(0, |idea| idea.notes(Layer::ALL[i]).len());
        button(ui, at(12.0, y, 46.0, 24.0), "Lock", CraftAct::Lock(i as u8), c.locks[i], "A locked layer stays when Generate writes a new idea");
        label(ui, mid, x0 + 68.0, y0 + y + 12.0, -1, t.text, name);
        if i < 3 {
            let l = i as u8;
            cycler(ui, at(140.0, y, 270.0, 24.0), c.sound_name(l), CraftAct::Sound(l, -1), CraftAct::Sound(l, 1), "The sound of the layer");
        } else {
            label(ui, small, x0 + 150.0, y0 + y + 12.0, -1, t.text_faint, "Eros Drum, factory kit");
        }
        label(ui, small, x0 + 424.0, y0 + y + 12.0, -1, t.text_faint, &format!("{n} notes"));
        button(ui, at(494.0, y, 58.0, 24.0), "MIDI", CraftAct::Midi(i as u8), false, "Save this layer as a MIDI file");
        button(ui, at(560.0, y, 88.0, 24.0), "Write again", CraftAct::Dice(i as u8), false, "Write this layer again");
    }

    // What Apply does, and Apply.
    button(ui, at(12.0, 350.0, 120.0, 24.0), "Mixer effects", CraftAct::Effects, c.effects, "A reverb, a delay, a soft clipper or a limiter on each channel's track");
    button(ui, at(140.0, 350.0, 120.0, 24.0), "Set the tempo", CraftAct::Tempo, c.tempo, "Apply sets the project's tempo to the idea's");
    button(ui, at(276.0, 350.0, 80.0, 24.0), "Listen", CraftAct::Listen, false, "Play the idea once (nothing is added to the project)");
    button(ui, at(362.0, 350.0, 60.0, 24.0), "Stop", CraftAct::Stop, false, "Stop the audition");
    button(ui, at(452.0, 346.0, 196.0, 32.0), "Apply to the project", CraftAct::Apply, false, "Four channels and their notes in the current pattern");
    button(ui, at(12.0, 390.0, 150.0, 24.0), "Reference sound...", CraftAct::Reference, c.reference.is_some(), "Take the tempo, the key and the mood from a sound (or drop one here)");
    let what = c.reference.as_ref().map_or("Drop a sound here, or choose one", |r| r.name.as_str());
    ui.c.push_clip(at(170.0, 390.0, W - 182.0, 24.0));
    label(ui, small, x0 + 172.0, y0 + 402.0, -1, t.text_faint, what);
    ui.c.pop_clip();
    ui.c.push_clip(at(8.0, 418.0, W - 16.0, 30.0));
    label(ui, small, x0 + 12.0, y0 + 432.0, -1, t.text_faint, &c.status);
    ui.c.pop_clip();
}
