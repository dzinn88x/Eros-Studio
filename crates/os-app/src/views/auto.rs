// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The mixer's AUTO window: Auto-Mix and Auto-Master (see `crate::auto_ui`).

use os_session::automix::Profile;
use os_ui::kit::lemon as lk;
use os_ui::{Font, Rect};

use super::strum::{label, led};
use super::{FrameInfo, Look};
use crate::app::{Action, State, Ui, Win};
use crate::auto_ui::{AutoAct, Kind};
use crate::icons::{self, Icon};

pub const W: f32 = 380.0;
const TOP: f32 = 206.0;
const ROW: f32 = 18.0;
/// Rows shown at most; more are summed up in a line.
const MAX_ROWS: usize = 12;
/// Height with room for `rows` rows.
pub const SIZE: (f32, f32) = (W, TOP + 22.0 + ROW * 3.0 + 12.0);

pub fn height(s: &State) -> f32 {
    TOP + 22.0 + ROW * s.auto.rows.len().clamp(1, MAX_ROWS + 1) as f32 + 12.0
}

pub fn rect(s: &State) -> Rect {
    Rect::new(s.auto.pos.0, s.auto.pos.1, W, height(s))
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
    let (bg, line, panel) = (t.s(0x2f3335), t.s(0x16191a), t.s(0x272b2d));
    if lemon {
        lk::outlined(ui.c, win, lk::r_panel(t), line, bg);
    } else {
        ui.c.fill_rect(win, line);
        ui.c.fill_rect(win.inset(1.0), bg);
    }
    ui.hit(win, Action::Swallow, "");
    ui.hit(at(1.0, 1.0, W - 30.0, 26.0), Action::WinDrag(Win::Auto), "");
    let (lf, small) = (Font::new(15), Font::new(13));
    label(ui, Font::new(17), x0 + 8.0, y0 + 15.0, -1, t.text, "AUTO - Auto-Mix and Auto-Master");
    let close = at(W - 20.0, 10.0, 10.0, 10.0);
    let hov = ui.hit(close.outset(4.0), Action::CloseWin(Win::Auto), "Close");
    icons::draw(ui.c, Icon::Close, close.outset(1.0), if hov { t.tx(0xffffff) } else { t.glyph });
    let a = &s.auto;
    let busy = a.busy();

    // Mode: direct, or with a reference song.
    for (i, (on, name, hint)) in [
        (!a.with_reference, "Direct (no reference)", "Works with the chosen profile alone"),
        (a.with_reference, "With a reference song", "Moves the level and balance toward a song you load"),
    ]
    .into_iter()
    .enumerate()
    {
        let x = 14.0 + 175.0 * i as f32;
        let hov = ui.hit(at(x - 8.0, 34.0, 170.0, 18.0), Action::Auto(AutoAct::Reference(i == 1)), hint);
        led(ui, x0 + x, y0 + 43.0, on, hov, false);
        label(ui, lf, x0 + x + 11.0, y0 + 43.0, -1, if hov { t.tx(0xffffff) } else { t.text }, name);
    }
    // Profiles.
    label(ui, small, x0 + 10.0, y0 + 67.0, -1, t.text_dim, "Profile");
    let short = ["Balanced", "Pop", "Trap", "EDM", "Rock"];
    for (i, p) in Profile::ALL.into_iter().enumerate() {
        let r = at(60.0 + 62.0 * i as f32, 58.0, 58.0, 18.0);
        let hov = ui.hit(r, Action::Auto(AutoAct::Profile(p)), p.label());
        super::button_face(ui, r, if a.profile == p { Look::On } else if hov { Look::Hover } else { Look::Off });
        label(ui, small, r.cx(), r.cy(), 0, if hov || a.profile == p { t.tx(0xffffff) } else { t.text }, short[i]);
    }
    // The reference song.
    let r = at(10.0, 84.0, 150.0, 20.0);
    let hov = ui.hit(r, Action::Auto(AutoAct::LoadReference), "Load a reference song (.wav / .mp3 / .flac)");
    super::button_face(ui, r, if hov { Look::Hover } else { Look::Off });
    label(ui, small, r.cx(), r.cy(), 0, if hov { t.tx(0xffffff) } else { t.text }, "Load reference song...");
    let name = a.reference.as_ref().and_then(|(p, _)| p.file_name()).map_or_else(|| "none loaded".to_string(), |n| n.to_string_lossy().into_owned());
    ui.c.push_clip(at(170.0, 84.0, W - 180.0, 20.0));
    label(ui, small, x0 + 172.0, y0 + 94.0, -1, if a.with_reference { t.text } else { t.text_faint }, &name);
    ui.c.pop_clip();

    // The two runs.
    for (i, (kind, name, hint)) in [
        (Kind::Mix, "Auto-Mix", "Levels and pans every track that plays a sample"),
        (Kind::Master, "Auto-Master", "Sets the master's level for the mix as it stands"),
    ]
    .into_iter()
    .enumerate()
    {
        let r = at(10.0 + 182.0 * i as f32, 112.0, 176.0, 34.0);
        let hov = !busy && ui.hit(r, Action::Auto(AutoAct::Run(kind)), hint);
        super::button_face(ui, r, if busy { Look::Off } else if hov { Look::Hot } else { Look::Off });
        label(ui, Font::new(17), r.cx(), r.cy(), 0, if busy { t.text_faint } else if hov { t.tx(0xffffff) } else { t.text }, name);
    }
    // Progress and what happened.
    let bar = at(10.0, 154.0, W - 20.0, 8.0);
    ui.c.fill_rect(bar, line);
    if let Some(p) = a.progress() {
        ui.c.fill_rect(Rect::new(bar.x, bar.y, bar.w * p.max(0.04), bar.h), t.h(0xff6a35));
    }
    ui.c.push_clip(at(10.0, 164.0, W - 20.0, 16.0));
    label(ui, small, x0 + 10.0, y0 + 172.0, -1, t.text_dim, &a.status);
    ui.c.pop_clip();
    for (i, (name, hint, act, on)) in [
        ("Compare before / after (A/B)", "Switches every change off and on again to hear the difference", AutoAct::Bypass, a.bypass),
        ("Revert / clear AUTO", "Puts every value back as it was before AUTO", AutoAct::Revert, false),
    ]
    .into_iter()
    .enumerate()
    {
        let r = at(10.0 + 182.0 * i as f32, 182.0, 176.0, 20.0);
        let off = !a.applied();
        let hov = !off && ui.hit(r, Action::Auto(act), hint);
        super::button_face(ui, r, if on { Look::On } else if hov { Look::Hover } else { Look::Off });
        label(ui, small, r.cx(), r.cy(), 0, if off { t.text_faint } else if hov || on { t.tx(0xffffff) } else { t.text }, name);
    }

    // Intensity of each track the runs changed: eleven cells, 0%..100%.
    let ry = TOP + 2.0;
    label(ui, small, x0 + 10.0, y0 + ry + 8.0, -1, t.text_dim, "Intensity per track");
    if a.rows.is_empty() {
        label(ui, small, x0 + 12.0, y0 + ry + 8.0 + ROW, -1, t.text_faint, "Nothing applied yet.");
    }
    for (i, row) in a.rows.iter().take(MAX_ROWS).enumerate() {
        let y = ry + 22.0 + ROW * i as f32;
        ui.c.push_clip(at(10.0, y, 110.0, ROW));
        label(ui, small, x0 + 10.0, y0 + y + ROW / 2.0, -1, t.text, &row.name);
        ui.c.pop_clip();
        let level = (row.intensity * 10.0).round() as u8;
        for c in 0..=10u8 {
            let r = at(124.0 + 19.0 * f32::from(c), y + 3.0, 17.0, ROW - 6.0);
            let hov = ui.hit(r.outset(1.0), Action::Auto(AutoAct::Intensity(i, c)), format!("{}%", u32::from(c) * 10));
            let lit = c <= level && !(c == 0 && level > 0) || c == level;
            ui.c.fill_rect(r, if lit && c > 0 || (c == 0 && level == 0) { t.h(0xff6a35) } else if hov { t.s(0x464a4d) } else { panel });
        }
        label(ui, small, x0 + W - 8.0, y0 + y + ROW / 2.0, 1, t.text_dim, &format!("{}%", (row.intensity * 100.0).round()));
    }
    if a.rows.len() > MAX_ROWS {
        let y = ry + 22.0 + ROW * MAX_ROWS as f32;
        label(ui, small, x0 + 10.0, y0 + y + ROW / 2.0, -1, t.text_faint, &format!("+ {} more tracks at their full plan", a.rows.len() - MAX_ROWS));
    }
}
