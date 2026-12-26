// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Keyboard shortcuts window (see `crate::keymap_ui`): search by name and by key, the windows down the left, the
//! actions with their two shortcuts, the profiles, import and export, and the conflict question.

use os_ui::kit::lemon as lk;
use os_ui::{Font, Rect};

use super::strum::label;
use super::{FrameInfo, Look};
use crate::app::{Action, State, Ui, Win};
use crate::icons::{self, Icon};
use crate::keymap::{self, Ctx};
use crate::keymap_ui::KmAct;

pub const W: f32 = 780.0;
pub const H: f32 = 540.0;
pub const SIZE: (f32, f32) = (W, H);
const ROW_H: f32 = 22.0;
const LIST_Y: f32 = 112.0;
const LIST_B: f32 = H - 34.0;

pub fn rect(s: &State) -> Rect {
    Rect::new(s.keymap.pos.0, s.keymap.pos.1, W, H)
}

pub fn bounds(s: &State) -> Rect {
    rect(s).outset(1.0)
}

/// How many rows the list shows.
pub fn visible() -> usize {
    ((LIST_B - LIST_Y) / ROW_H) as usize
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
    ui.hit(at(1.0, 1.0, W - 30.0, 26.0), Action::WinDrag(Win::Keymap), "");
    label(ui, Font::new(17), x0 + 8.0, y0 + 15.0, -1, t.text, "KEYBOARD SHORTCUTS");
    let close = at(W - 20.0, 10.0, 10.0, 10.0);
    let hov = ui.hit(close.outset(4.0), Action::CloseWin(Win::Keymap), "Close");
    icons::draw(ui.c, Icon::Close, close.outset(1.0), if hov { t.tx(0xffffff) } else { t.glyph });

    let k = &s.keymap;
    let km = keymap::current();
    let button = |ui: &mut Ui, r: Rect, text: &str, act: KmAct, on: bool, hint: &'static str| {
        let hov = ui.hit(r, Action::Keymap(act), hint);
        super::button_face(ui, r, if on { Look::On } else if hov { Look::Hover } else { Look::Off });
        label(ui, Font::new(12), r.cx(), r.cy(), 0, if hov || on { t.tx(0xffffff) } else { t.text }, text);
    };
    // Row 1: the two searches.
    let sb = at(8.0, 32.0, 250.0, 22.0);
    ui.c.fill_rect(sb, t.s(0x0e1015));
    ui.hit(sb, Action::Keymap(KmAct::Search), "Search by name: Stems, Mixer, Quantize...");
    let (text, ink) = if k.search.is_empty() && !k.typing { ("Search by action name".to_string(), t.text_faint) } else { (format!("{}{}", k.search, if k.typing { "|" } else { "" }), t.text) };
    label(ui, Font::new(13), sb.x + 6.0, sb.cy(), -1, ink, &text);
    let by = match (&k.by_key, k.listening) {
        (_, true) => "Press the keys...".to_string(),
        (Some(c), _) => format!("Key: {}", c.text()),
        _ => "Search by shortcut".to_string(),
    };
    button(ui, at(266.0, 32.0, 170.0, 22.0), &by, KmAct::ByKey, k.listening || k.by_key.is_some(), "Press a key combination to see which action uses it");
    button(ui, at(444.0, 32.0, 70.0, 22.0), "Clear", KmAct::ClearFilter, false, "Clear both searches");
    button(ui, at(W - 250.0, 32.0, 78.0, 22.0), "Import...", KmAct::Import, false, "Read a .ekeymap file");
    button(ui, at(W - 168.0, 32.0, 78.0, 22.0), "Export...", KmAct::Export, false, "Save the shortcuts as a .ekeymap file");
    button(ui, at(W - 86.0, 32.0, 78.0, 22.0), "Reset all", KmAct::ResetAll, false, "Every shortcut back to the shipped one");
    // Row 2: the profiles.
    let names = ["Eros default", "Ableton Live style", "Logic Pro style", "Notebook / compact"];
    for (i, n) in names.iter().enumerate() {
        let on = if i == 0 { km.profile.is_empty() || km.profile == keymap::PROFILES[0] } else { km.profile == keymap::PROFILES[i] };
        button(ui, at(8.0 + 190.0 * i as f32, 60.0, 184.0, 22.0), n, KmAct::Profile(i), on && !km.over.is_empty() == (i != 0) || (i == 0 && km.is_default()), keymap::PROFILES[i]);
    }
    // The windows down the left.
    let cats: Vec<(&str, usize)> = std::iter::once(("All", 0)).chain(Ctx::ALL.iter().enumerate().map(|(i, c)| (c.label(), i + 1))).collect();
    for (n, (name, id)) in cats.iter().enumerate() {
        button(ui, at(8.0, 90.0 + 25.0 * n as f32, 150.0, 22.0), name, KmAct::Cat(*id), k.cat == *id, "Show only this window's shortcuts");
    }
    // The list.
    let rows = k.rows(&km);
    let list = at(166.0, LIST_Y - 20.0, W - 174.0, LIST_B - LIST_Y + 20.0);
    ui.c.fill_rect(list, t.s(0x1f2223));
    ui.hit(list, Action::Keymap(KmAct::List), "");
    label(ui, Font::new(11), list.x + 6.0, list.y + 9.0, -1, t.text_dim, "Action");
    label(ui, Font::new(11), list.x + 300.0, list.y + 9.0, -1, t.text_dim, "Shortcut");
    label(ui, Font::new(11), list.x + 428.0, list.y + 9.0, -1, t.text_dim, "Second shortcut");
    let first = k.scroll.min(rows.len().saturating_sub(1));
    for (n, &i) in rows.iter().skip(first).take(visible()).enumerate() {
        let e = &keymap::entries()[i];
        let y = y0 + LIST_Y + ROW_H * n as f32;
        let now = km.of(i);
        let changed = km.over.contains_key(&e.id);
        let r = Rect::new(list.x, y, list.w, ROW_H);
        if n % 2 == 1 {
            ui.c.fill_rect(r, t.s(0x242728));
        }
        let name = if k.cat == 0 { format!("{}  ({})", e.name, e.ctx.label()) } else { e.name.to_string() };
        label(ui, Font::new(12), r.x + 6.0, r.cy(), -1, if changed { t.tx(0xffffff) } else { t.text }, &name);
        for slot in 0..2 {
            let b = Rect::new(r.x + 296.0 + 128.0 * slot as f32, y + 1.0, 122.0, ROW_H - 2.0);
            let on = k.capture == Some((i, slot));
            let txt = if on { "Press the keys...".to_string() } else { now.get(slot).map_or("-".to_string(), keymap::Chord::text) };
            let hov = ui.hit(b, Action::Keymap(KmAct::Capture(i, slot)), "Click, then press the new combination (Esc cancels)");
            super::button_face(ui, b, if on { Look::On } else if hov { Look::Hover } else { Look::Off });
            label(ui, Font::new(12), b.cx(), b.cy(), 0, if on || hov { t.tx(0xffffff) } else { t.text }, &txt);
            if slot < now.len() && !on {
                let x = Rect::new(b.right() - 11.0, b.y + 5.0, 8.0, 8.0);
                if ui.hit(x.outset(2.0), Action::Keymap(KmAct::Clear(i, slot)), "Remove this shortcut") {
                    icons::draw(ui.c, Icon::Close, x, t.tx(0xffffff));
                }
            }
        }
        if changed {
            let b = Rect::new(r.x + 556.0, y + 1.0, 44.0, ROW_H - 2.0);
            let hov = ui.hit(b, Action::Keymap(KmAct::Reset(i)), "Back to the shipped shortcut");
            super::button_face(ui, b, if hov { Look::Hover } else { Look::Off });
            label(ui, Font::new(11), b.cx(), b.cy(), 0, t.text, "Reset");
        }
    }
    if rows.is_empty() {
        label(ui, Font::new(13), list.cx(), list.cy(), 0, t.text_dim, "No action matches");
    }
    label(ui, Font::new(12), x0 + 8.0, y0 + H - 17.0, -1, t.text_dim, &if k.status.is_empty() { format!("{} of {} actions", rows.len(), keymap::entries().len()) } else { k.status.clone() });
    // The conflict question.
    if let Some(p) = &k.pending {
        let panel = at(120.0, H - 150.0, W - 240.0, 120.0);
        ui.c.fill_rect(panel.outset(2.0), t.s(0x0e1015));
        ui.c.fill_rect(panel, t.s(0x3b4144));
        ui.hit(panel, Action::Swallow, "");
        let names: Vec<String> = p.with.iter().map(|&j| format!("{} ({})", keymap::entries()[j].name, keymap::entries()[j].ctx.label())).collect();
        label(ui, Font::new(13), panel.x + 12.0, panel.y + 18.0, -1, t.text, &format!("{} is already used by:", p.chord.text()));
        for (n, name) in names.iter().take(3).enumerate() {
            label(ui, Font::new(12), panel.x + 24.0, panel.y + 38.0 + 15.0 * n as f32, -1, t.tx(0xffffff), name);
        }
        button(ui, Rect::new(panel.x + 12.0, panel.bottom() - 34.0, 200.0, 24.0), "Replace (remove from the other)", KmAct::Replace, false, "The key goes to this action; the other loses it");
        button(ui, Rect::new(panel.x + 220.0, panel.bottom() - 34.0, 170.0, 24.0), "Keep both", KmAct::KeepBoth, false, "Both use it (fine when the windows differ)");
        button(ui, Rect::new(panel.x + 398.0, panel.bottom() - 34.0, 90.0, 24.0), "Cancel", KmAct::Cancel, false, "Leave it as it was");
    }
}
