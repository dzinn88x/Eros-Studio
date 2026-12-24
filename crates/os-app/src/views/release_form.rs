// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! The "Metadata & cover" form (`crate::release_form::ReleaseForm`): one labelled field per row, the tempo and key the
//! files get, the cover's kind and size with its 1:1 warning, then Cancel and Accept.

use os_ui::{Font, Rect};

use super::dialog::{button, field, frame, hit, panel, place, BTN_H, BTN_W};
use super::project_forms::{check, label};
use crate::app::{Action, State, Ui};
use crate::dialog::{DHit, Modal};
use crate::project_forms::FHit;
use crate::release_form::{self as rf, ReleaseForm};
use os_session::release::{self, IsrcState};

pub const W: f32 = 520.0;
const ROW: f32 = 28.0;

pub fn height() -> f32 {
    34.0 + 12.0 * ROW + 24.0 + 84.0 + 12.0 + BTN_H + 14.0
}

pub fn paint(ui: &mut Ui, s: &State, m: &Modal, f: &ReleaseForm) {
    let r = place(s, m, W, height());
    frame(ui, r, rf::TITLE);
    panel(ui, Rect::new(r.x + 5.0, r.y + 28.0, r.w - 10.0, r.h - 28.0 - 44.0));
    let t = ui.t;
    let font = Font::new(13);
    let (lx, fx) = (r.x + 16.0, r.x + 140.0);
    let fw = r.right() - 16.0 - fx;
    let mut y = r.y + 36.0;
    for (i, name) in rf::LABELS.iter().enumerate() {
        label(ui, lx, y + 4.0, name, true);
        let w = if i == rf::ISRC { fw - 110.0 } else { fw };
        let hint = if i == rf::LYRICS { "Lyrics (a line break shows as  /  )" } else { "Written into the exported files" };
        field(ui, Rect::new(fx, y, w, 24.0), &f.fields[i], f.focus == i, DHit::Form(FHit::Field(i as u8)), hint);
        if i == rf::ISRC {
            let (txt, ink) = match release::isrc_state(f.fields[i].text.trim()) {
                IsrcState::Empty => ("", t.text_dim),
                IsrcState::Valid => ("valid", t.glyph),
                IsrcState::Invalid => ("CC-XXX-YY-NNNNN", t.text_faint),
            };
            ui.c.text(font, fx + w + 8.0, y + 4.0, ink, txt);
        }
        y += ROW;
    }
    y += 4.0;
    let tempo = if f.bpm.is_empty() { "-".to_string() } else { f.bpm.clone() };
    let key = if f.key.is_empty() { "-".to_string() } else { f.key.clone() };
    ui.c.text(font, lx, y, t.text_dim, &format!("Tempo {tempo}   Key {key}   (from the project)"));
    y += 24.0;
    let cover = match (f.picture, &f.cover) {
        (Some((m, w, h, n)), _) => format!("Cover: {} {w}x{h}, {} KB", if m == "image/png" { "PNG" } else { "JPEG" }, n.div_ceil(1024)),
        _ => "Cover: none".to_string(),
    };
    ui.c.text(font, lx, y + 4.0, t.text, &cover);
    let bw = |ui: &mut Ui, s: &str| (ui.c.text_width(font, s) + 24.0).round();
    let (cw, rw) = (bw(ui, "Choose..."), bw(ui, "Remove"));
    let choose = Rect::new(r.right() - 16.0 - cw, y, cw, 24.0);
    let remove = Rect::new(choose.x - 6.0 - rw, y, rw, 24.0);
    for (b, text, h, hint) in [(choose, "Choose...", FHit::Folder, "Pick a PNG or JPEG picture"), (remove, "Remove", FHit::Skip, "Leave the cover out")] {
        let act = Action::Dlg(DHit::Form(h));
        let down = ui.down(b, &act);
        let hov = ui.hit(b, act, hint);
        button(ui, b, text, false, hov, down, false);
    }
    check(ui, lx, y + 40.0, "Square crop (1:1) when exporting", f.square, true, FHit::Check(0), "Stores want a 1:1 cover");
    check(ui, lx, y + 64.0, "Use artist, producer, label and copyright for new projects", f.remember, true, FHit::Check(1), "Remember them as the defaults of new projects");
    if f.not_square() {
        ui.c.text(font, lx + 240.0, y + 33.0, t.text_faint, "This cover is not 1:1");
    }
    // Accept and Cancel.
    let by = r.bottom() - 12.0 - BTN_H;
    let aw = (ui.c.text_width(font, "Accept") + 28.0).max(BTN_W).round();
    let a = Rect::new(r.right() - 12.0 - aw, by, aw, BTN_H);
    let act = Action::Dlg(DHit::Form(FHit::Main));
    let down = ui.down(a, &act);
    let hov = ui.hit(a, act, "Keep these data (Enter)");
    button(ui, a, "Accept", true, hov, down, false);
    let c = Rect::new(a.x - 6.0 - BTN_W, by, BTN_W, BTN_H);
    let act = Action::Dlg(DHit::Cancel);
    let down = ui.down(c, &act);
    let hov = ui.hit(c, act, "Close without changes (Esc)");
    button(ui, c, "Cancel", false, hov, down, false);
    let _ = hit;
}
