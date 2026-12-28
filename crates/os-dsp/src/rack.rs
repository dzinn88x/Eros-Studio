// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The Bass / 808 / Log Drum tabs of Eros DrumPad: each tab plays one Eros Bass patch (`.ebass`) on the 16 pads, as 16
//! consecutive notes (or the notes of a scale), and a whole session (`.drumsession`: the drum kit and every tab) as text.

use crate::bass::{Bass, Patch};
use crate::drumpad::{Kit, BASE_NOTE, PADS};

/// How many bass tabs a session holds.
pub const MAX_TABS: usize = 4;

macro_rules! names {
    ($ty:ty, $($v:path => $s:expr),+ $(,)?) => {
        impl $ty {
            pub const ALL: &'static [$ty] = &[$($v),+];
            pub fn name(self) -> &'static str {
                match self { $($v => $s),+ }
            }
            pub fn of(name: &str) -> Option<$ty> {
                Self::ALL.iter().copied().find(|v| v.name() == name)
            }
        }
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    Chromatic,
    Major,
    Minor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    HarmonicMinor,
    PentMajor,
    PentMinor,
    Blues,
}

names!(Scale,
    Scale::Chromatic => "chromatic", Scale::Major => "major", Scale::Minor => "minor", Scale::Dorian => "dorian", Scale::Phrygian => "phrygian",
    Scale::Lydian => "lydian", Scale::Mixolydian => "mixolydian", Scale::HarmonicMinor => "harmonic minor", Scale::PentMajor => "pentatonic major",
    Scale::PentMinor => "pentatonic minor", Scale::Blues => "blues");

impl Scale {
    /// The semitones above the scale's root that belong to it.
    pub fn steps(self) -> &'static [u8] {
        match self {
            Scale::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Scale::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Scale::Lydian => &[0, 2, 4, 6, 7, 9, 11],
            Scale::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Scale::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Scale::PentMajor => &[0, 2, 4, 7, 9],
            Scale::PentMinor => &[0, 3, 5, 7, 10],
            Scale::Blues => &[0, 3, 5, 6, 7, 10],
        }
    }
}

/// One Bass / 808 / Log Drum tab.
#[derive(Debug, Clone, PartialEq)]
pub struct BassTab {
    pub patch: Patch,
    /// The note of pad 1 (MIDI number).
    pub root: u8,
    pub scale: Scale,
    /// The scale's root note, 0 (C) to 11 (B).
    pub scale_root: u8,
    /// The pads show which notes are in the scale.
    pub highlight: bool,
    /// The pads hold only notes of the scale.
    pub lock: bool,
}

impl BassTab {
    pub fn new(patch: Patch) -> BassTab {
        BassTab { patch, root: 36, scale: Scale::Minor, scale_root: 0, highlight: true, lock: false }
    }

    pub fn in_scale(&self, note: u8) -> bool {
        let rel = (note as i32 - self.scale_root as i32).rem_euclid(12) as u8;
        self.scale.steps().contains(&rel)
    }

    /// The note pad `pad` (0-based) plays.
    pub fn note_of_pad(&self, pad: usize) -> u8 {
        let pad = pad.min(PADS - 1);
        if !self.lock || self.scale == Scale::Chromatic {
            return (self.root as usize + pad).min(127) as u8;
        }
        let mut note = self.root.min(127);
        while !self.in_scale(note) && note < 127 {
            note += 1;
        }
        let mut left = pad;
        while left > 0 && note < 127 {
            note += 1;
            if self.in_scale(note) {
                left -= 1;
            }
        }
        note
    }

    /// What a key played to the tab sounds as: the 16 pad keys map to the tab's notes, any other key plays as it is.
    pub fn note_of_key(&self, key: u8) -> u8 {
        match key.checked_sub(BASE_NOTE) {
            Some(n) if (n as usize) < PADS => self.note_of_pad(n as usize),
            _ => key,
        }
    }
}

/// The tabs as the audio thread plays them: one bass voice for each.
pub struct BassRack {
    tabs: Vec<BassTab>,
    engines: Vec<Bass>,
}

impl BassRack {
    pub fn new(rate: f32) -> BassRack {
        BassRack { tabs: Vec::with_capacity(MAX_TABS), engines: (0..MAX_TABS).map(|_| Bass::new(rate)).collect() }
    }

    pub fn set_rate(&mut self, rate: f32) {
        for e in &mut self.engines {
            e.set_rate(rate);
        }
    }

    pub fn tabs(&self) -> &[BassTab] {
        &self.tabs
    }

    /// Takes `other` as the tabs and leaves the old ones in its place, for the caller to drop on another thread (nothing
    /// is allocated or freed here; `other` holds at most [`MAX_TABS`]).
    pub fn swap_tabs(&mut self, other: &mut Vec<BassTab>) {
        std::mem::swap(&mut self.tabs, other);
        for i in self.tabs.len()..MAX_TABS {
            self.engines[i].all_off();
        }
    }

    pub fn note_on(&mut self, tab: usize, key: u8, vel: f32) {
        if let (Some(t), Some(e)) = (self.tabs.get(tab), self.engines.get_mut(tab)) {
            e.note_on(t.note_of_key(key), vel);
        }
    }

    pub fn note_off(&mut self, tab: usize, key: u8) {
        if let (Some(t), Some(e)) = (self.tabs.get(tab), self.engines.get_mut(tab)) {
            e.note_off(t.note_of_key(key));
        }
    }

    pub fn all_off(&mut self) {
        for e in &mut self.engines {
            e.all_off();
        }
    }

    pub fn active(&self) -> bool {
        self.engines.iter().take(self.tabs.len()).any(|e| e.active())
    }

    /// Adds the sound of every tab to `l` and `r`.
    pub fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        for (t, e) in self.tabs.iter_mut().zip(&mut self.engines) {
            // The engine plays the tab's patch for this block (a swap, not a copy).
            std::mem::swap(&mut e.patch, &mut t.patch);
            e.render(l, r);
            std::mem::swap(&mut e.patch, &mut t.patch);
        }
    }
}

/// A whole session: the drum kit and the bass tabs (`.drumsession`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Session {
    pub kit: Kit,
    pub tabs: Vec<BassTab>,
}

impl Session {
    pub fn to_text(&self) -> String {
        let mut t = String::from("# Eros DrumPad session (.drumsession)\nformat = 1\n[kit]\n");
        t += &self.kit.to_text();
        for tab in &self.tabs {
            t += &format!(
                "[tab]\nroot = {}\nscale = {}\nscale_root = {}\nhighlight = {}\nlock = {}\n[patch]\n{}",
                tab.root,
                tab.scale.name(),
                tab.scale_root,
                tab.highlight,
                tab.lock,
                tab.patch.to_text()
            );
        }
        t
    }

    /// Reads a session; text with no sections is taken as a kit alone. The second value counts lines that were skipped.
    pub fn from_text(text: &str) -> (Session, usize) {
        #[derive(PartialEq, Clone, Copy)]
        enum In {
            Head,
            Kit,
            Tab,
            Patch,
        }
        if !text.lines().any(|l| matches!(l.trim(), "[kit]" | "[tab]" | "[patch]")) {
            let (kit, skipped) = Kit::from_text(text);
            return (Session { kit, tabs: Vec::new() }, skipped);
        }
        let (mut kit_text, mut skipped) = (String::new(), 0);
        let mut tabs: Vec<(BassTab, String)> = Vec::new();
        let mut at = In::Head;
        for line in text.lines() {
            match line.trim() {
                "[kit]" => at = In::Kit,
                "[tab]" => {
                    at = In::Tab;
                    tabs.push((BassTab::new(Patch::default()), String::new()));
                }
                "[patch]" => at = if tabs.is_empty() { In::Head } else { In::Patch },
                l => match at {
                    In::Kit => {
                        kit_text += line;
                        kit_text.push('\n');
                    }
                    In::Patch => {
                        if let Some((_, p)) = tabs.last_mut() {
                            *p += line;
                            p.push('\n');
                        }
                    }
                    In::Tab => {
                        let tab = &mut tabs.last_mut().expect("a tab section has a tab").0;
                        let ok = l.split_once('=').is_some_and(|(k, v)| {
                            let v = v.trim();
                            match k.trim() {
                                "root" => v.parse().map(|n: u8| tab.root = n.min(127)).is_ok(),
                                "scale" => Scale::of(v).map(|s| tab.scale = s).is_some(),
                                "scale_root" => v.parse().map(|n: u8| tab.scale_root = n % 12).is_ok(),
                                "highlight" => v.parse().map(|b| tab.highlight = b).is_ok(),
                                "lock" => v.parse().map(|b| tab.lock = b).is_ok(),
                                _ => false,
                            }
                        });
                        if !ok && !l.is_empty() && !l.starts_with('#') {
                            skipped += 1;
                        }
                    }
                    In::Head => {}
                },
            }
        }
        let (kit, s) = Kit::from_text(&kit_text);
        skipped += s;
        let tabs = tabs
            .into_iter()
            .take(MAX_TABS)
            .map(|(mut tab, p)| {
                let (patch, s) = Patch::from_text(&p);
                skipped += s;
                tab.patch = patch;
                tab
            })
            .collect();
        (Session { kit, tabs }, skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab() -> BassTab {
        BassTab::new(crate::bass::factory().into_iter().next().unwrap())
    }

    #[test]
    fn sixteen_pads_are_sixteen_consecutive_notes_or_the_notes_of_the_scale() {
        let mut t = tab();
        t.root = 36;
        assert_eq!((0..16).map(|i| t.note_of_pad(i)).collect::<Vec<_>>(), (36..52).collect::<Vec<u8>>());
        t.lock = true;
        t.scale = Scale::Major;
        t.scale_root = 0;
        let notes: Vec<u8> = (0..16).map(|i| t.note_of_pad(i)).collect();
        assert!(notes.iter().all(|n| t.in_scale(*n)), "{notes:?}");
        assert_eq!(&notes[..8], &[36, 38, 40, 41, 43, 45, 47, 48]);
        // A root that is not in the scale starts on the next note that is.
        t.scale = Scale::Minor;
        t.scale_root = 9;
        t.root = 36;
        assert_eq!(t.note_of_pad(0), 36, "C is in A minor");
        t.scale = Scale::Major;
        t.scale_root = 2; // D major has no C: pad 1 moves up to C#
        assert_eq!(t.note_of_pad(0), 37);
        assert!(t.in_scale(t.note_of_pad(0)));
        // Keys: the pad keys map, others play as they are.
        t.lock = false;
        t.root = 24;
        assert_eq!(t.note_of_key(BASE_NOTE + 2), 26);
        assert_eq!(t.note_of_key(60), 60);
        assert!(Scale::Chromatic.steps().len() == 12 && Scale::ALL.iter().all(|s| Scale::of(s.name()) == Some(*s)));
    }

    #[test]
    fn a_rack_plays_each_tab_with_its_own_patch_and_keeps_the_patches() {
        let mut rack = BassRack::new(48000.0);
        let mut tabs = vec![tab(), tab()];
        tabs[1].root = 48;
        let before = tabs[0].patch.clone();
        rack.swap_tabs(&mut tabs);
        assert!(tabs.is_empty());
        let (mut l, mut r) = (vec![0.0; 4800], vec![0.0; 4800]);
        rack.render(&mut l, &mut r);
        assert!(l.iter().all(|v| *v == 0.0), "silent until a note");
        rack.note_on(0, BASE_NOTE, 1.0);
        assert!(rack.active());
        rack.render(&mut l, &mut r);
        let peak = l.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.01, "tab 1 sounds (peak {peak})");
        assert_eq!(rack.tabs()[0].patch, before, "the patch is back in its tab");
        rack.note_off(0, BASE_NOTE);
        rack.note_on(5, 40, 1.0); // no such tab: nothing happens
        rack.all_off();
        // Taking the tabs away silences the voices of tabs that are gone.
        let mut one = vec![tab()];
        rack.note_on(1, BASE_NOTE, 1.0);
        rack.swap_tabs(&mut one);
        assert_eq!(one.len(), 2);
        assert!(!rack.engines[1].active());
    }

    #[test]
    fn a_session_round_trips_and_a_bare_kit_reads_as_a_session() {
        let mut s = Session::default();
        s.kit.name = "Trap".into();
        s.kit.pads[3].path = "/x/snare.wav".into();
        s.kit.pads[3].reverse = true;
        let mut t = tab();
        t.root = 30;
        t.scale = Scale::Dorian;
        t.scale_root = 7;
        t.lock = true;
        t.highlight = false;
        t.patch.gain = 0.5;
        s.tabs = vec![t.clone(), tab()];
        let text = s.to_text();
        let (back, skipped) = Session::from_text(&text);
        assert_eq!(skipped, 0, "{text}");
        assert_eq!(back.tabs.len(), 2);
        assert_eq!(back.tabs[0], t);
        assert_eq!(back.kit.name, "Trap");
        assert!(back.kit.pads[3].reverse && back.kit.pads[3].path == "/x/snare.wav");
        let (bare, _) = Session::from_text(&s.kit.to_text());
        assert!(bare.tabs.is_empty() && bare.kit.pads[3].reverse);
        let (junk, skipped) = Session::from_text("[tab]\nroot = banana\n[patch]\nname = x\n");
        assert_eq!(junk.tabs.len(), 1);
        assert!(skipped >= 1);
    }
}
