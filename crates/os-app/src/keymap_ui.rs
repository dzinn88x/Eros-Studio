// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Keyboard shortcuts window (Options ▸ Keyboard shortcuts...): every action with a shortcut, found by name or by the
//! key it uses, grouped by window, each with a first and a second shortcut taken by pressing the keys, the shipped
//! profiles and `.ekeymap` import and export. A choice takes effect at once and is kept in the user folder
//! (`crate::keymap`).

use crate::app::{App, Win};
use crate::keymap::{self, Chord, Ctx, Keymap};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum KmAct {
    /// A category: 0 all, then the windows of `Ctx::ALL`.
    Cat(usize),
    /// The search box takes the keyboard.
    Search,
    /// The next key pressed is what to look for.
    ByKey,
    ClearFilter,
    /// Entry `i`'s shortcut number `slot` is to be pressed.
    Capture(usize, usize),
    /// Entry `i`'s shortcut number `slot` goes.
    Clear(usize, usize),
    Reset(usize),
    ResetAll,
    Profile(usize),
    Export,
    Import,
    /// The conflict question's answers.
    Replace,
    KeepBoth,
    Cancel,
    List,
}

#[derive(Debug, Clone)]
pub struct Pending {
    pub entry: usize,
    pub slot: usize,
    pub chord: Chord,
    pub with: Vec<usize>,
}

#[derive(Default)]
pub struct KeymapUi {
    pub pos: (f32, f32),
    pub placed: bool,
    pub search: String,
    pub typing: bool,
    pub listening: bool,
    pub by_key: Option<Chord>,
    pub cat: usize,
    pub scroll: usize,
    pub capture: Option<(usize, usize)>,
    pub pending: Option<Pending>,
    pub status: String,
}

impl KeymapUi {
    /// The entries to list now, in table order.
    pub fn rows(&self, km: &Keymap) -> Vec<usize> {
        let q = self.search.to_lowercase();
        keymap::entries()
            .iter()
            .enumerate()
            .filter(|(_, e)| self.cat == 0 || Ctx::ALL.get(self.cat - 1) == Some(&e.ctx))
            .filter(|(_, e)| q.is_empty() || e.name.to_lowercase().contains(&q))
            .filter(|(i, _)| self.by_key.as_ref().is_none_or(|c| km.of(*i).contains(c)))
            .map(|(i, _)| i)
            .collect()
    }
}

impl App {
    pub fn keymap_open(&mut self) {
        let s = &mut self.state;
        if !s.shown(Win::Keymap) && !s.keymap.placed {
            let (w, h) = crate::views::keymap::SIZE;
            s.keymap.pos = (((s.screen.0 - w) / 2.0).max(0.0).round(), ((s.screen.1 - h) / 2.0).max(crate::views::work_y(s)).round());
            s.keymap.placed = true;
        }
        s.raise(Win::Keymap);
        self.invalidate();
    }

    /// Keys while the window is in front and asks for one.
    pub fn keymap_key(&mut self, key: &crate::keys::Key, ctrl: bool, alt: bool) -> bool {
        use crate::keys::{Key, NamedKey};
        if !self.state.shown(Win::Keymap) || self.state.z.last() != Some(&Win::Keymap) {
            return false;
        }
        let shift = self.shift;
        let k = &mut self.state.keymap;
        let esc = matches!(key, Key::Named(NamedKey::Escape));
        if k.capture.is_some() || k.listening {
            if esc {
                (k.capture, k.listening) = (None, false);
            } else if let Some(c) = Chord::of_key(key, ctrl, alt, shift) {
                if let Some((entry, slot)) = k.capture.take() {
                    self.keymap_chosen(entry, slot, c);
                } else {
                    k.listening = false;
                    k.by_key = Some(c);
                    k.scroll = 0;
                }
            }
            self.invalidate();
            return true;
        }
        if k.pending.is_some() {
            if esc {
                k.pending = None;
                self.invalidate();
            }
            return true;
        }
        if k.typing && !ctrl && !alt {
            match key {
                Key::Named(NamedKey::Escape | NamedKey::Enter) => k.typing = false,
                Key::Named(NamedKey::Backspace) => {
                    k.search.pop();
                    k.scroll = 0;
                }
                Key::Named(NamedKey::Space) => k.search.push(' '),
                Key::Character(c) => {
                    k.search.push_str(c);
                    k.scroll = 0;
                }
                _ => return false,
            }
            self.invalidate();
            return true;
        }
        false
    }

    /// A shortcut was pressed for entry `entry`'s slot: set it, or ask when another action has it.
    fn keymap_chosen(&mut self, entry: usize, slot: usize, chord: Chord) {
        let km = keymap::current();
        let with = km.conflicts(entry, &chord);
        if with.is_empty() {
            self.keymap_set(entry, slot, chord, &[]);
        } else {
            self.state.keymap.pending = Some(Pending { entry, slot, chord, with });
        }
    }

    fn keymap_set(&mut self, entry: usize, slot: usize, chord: Chord, take_from: &[usize]) {
        let mut km = keymap::current();
        for &j in take_from {
            km.take_from(j, &chord);
        }
        km.set(entry, slot, Some(chord.clone()));
        km.profile.clear();
        keymap::install(km);
        keymap::save();
        self.state.keymap.status = format!("{} = {}", keymap::entries()[entry].name, chord.text());
    }

    pub fn keymap_act(&mut self, a: KmAct) {
        let mut km = keymap::current();
        let k = &mut self.state.keymap;
        match a {
            KmAct::Cat(c) => (k.cat, k.scroll) = (c, 0),
            KmAct::Search => k.typing = true,
            KmAct::ByKey => (k.listening, k.typing, k.capture) = (!k.listening, false, None),
            KmAct::ClearFilter => (k.search, k.by_key, k.scroll, k.typing) = (String::new(), None, 0, false),
            KmAct::Capture(i, s) => (k.capture, k.typing, k.listening, k.pending) = (Some((i, s)), false, false, None),
            KmAct::Clear(i, s) => {
                km.set(i, s, None);
                km.profile.clear();
                keymap::install(km);
                keymap::save();
            }
            KmAct::Reset(i) => {
                km.reset(i);
                keymap::install(km);
                keymap::save();
            }
            KmAct::ResetAll => {
                km.reset_all();
                keymap::install(km);
                keymap::save();
                self.state.keymap.status = "Every shortcut is the shipped one again".into();
            }
            KmAct::Profile(p) => {
                let name = keymap::PROFILES[p.min(3)];
                keymap::install(Keymap::from_profile(name));
                keymap::save();
                self.state.keymap.status = format!("Profile: {name}");
            }
            KmAct::Replace | KmAct::KeepBoth => {
                if let Some(p) = self.state.keymap.pending.take() {
                    let take: Vec<usize> = if a == KmAct::Replace { p.with.clone() } else { Vec::new() };
                    self.keymap_set(p.entry, p.slot, p.chord, &take);
                }
            }
            KmAct::Cancel => k.pending = None,
            KmAct::Export => {
                let dlg = crate::filedlg::FileDlg::new(crate::filedlg::Mode::Save, "Export keymap", "keymap export", crate::dialog::Then::KeymapExport)
                    .filter("Eros keymap", &["ekeymap"])
                    .name("shortcuts.ekeymap");
                self.file_dialog(dlg);
            }
            KmAct::Import => {
                let dlg = crate::filedlg::FileDlg::new(crate::filedlg::Mode::Open, "Import keymap", "keymap import", crate::dialog::Then::KeymapImport).filter("Eros keymap", &["ekeymap"]);
                self.file_dialog(dlg);
            }
            KmAct::List => {}
        }
        self.damage_win(Win::Keymap);
    }

    pub fn keymap_exported(&mut self, path: std::path::PathBuf) {
        let path = if path.extension().is_none() { path.with_extension("ekeymap") } else { path };
        self.state.keymap.status = match std::fs::write(&path, keymap::current().to_text()) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("{}: {e}", path.display()),
        };
        self.invalidate();
    }

    pub fn keymap_imported(&mut self, path: std::path::PathBuf) {
        self.state.keymap.status = match std::fs::read_to_string(&path) {
            Ok(t) => {
                let (km, skipped) = Keymap::from_text(&t);
                let n = km.over.len();
                keymap::install(km);
                keymap::save();
                format!("Read {n} shortcut{}{}", if n == 1 { "" } else { "s" }, if skipped > 0 { format!(", {skipped} line(s) skipped (unknown)") } else { String::new() })
            }
            Err(e) => format!("{}: {e}", path.display()),
        };
        self.invalidate();
    }
}
