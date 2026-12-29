// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! The notes Eros Voice sings on its own (the Sample tab): blocks on a grid of beats, each with a pitch and a syllable. A lyric typed
//! over a block spreads its syllables over the next blocks; pitches can snap to a scale; a flow (a rhythm for a genre) makes the
//! blocks for a few bars; harmony and ad-lib voices are shown as ghost notes. The score is saved as text and played back by the
//! plugin in time with the host.

use crate::rack::Scale;
use crate::voice::Syllable;

#[derive(Debug, Clone, PartialEq)]
pub struct ScoreNote {
    /// Where it starts and how long it is, in beats.
    pub start: f32,
    pub len: f32,
    pub pitch: u8,
    pub vel: f32,
    /// The syllable it sings ("" sings the plugin's lyric in turn).
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    pub notes: Vec<ScoreNote>,
    pub bars: u32,
    pub scale: Scale,
    /// The scale's root, 0 (C) to 11 (B).
    pub scale_root: u8,
    /// Pitches move only between the notes of the scale.
    pub snap: bool,
}

impl Default for Score {
    fn default() -> Score {
        Score { notes: Vec::new(), bars: 4, scale: Scale::Minor, scale_root: 9, snap: true }
    }
}

/// Genres of flow.
pub const FLOWS: [&str; 5] = ["Pop", "Ballad", "Rap", "Trap", "Reggaeton"];

fn lcg(seed: &mut u32) -> u32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *seed >> 8
}

impl Score {
    pub fn beats(&self) -> f32 {
        self.bars as f32 * 4.0
    }

    pub fn sort(&mut self) {
        self.notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    }

    pub fn in_scale(&self, pitch: u8) -> bool {
        let rel = (pitch as i32 - self.scale_root as i32).rem_euclid(12) as u8;
        self.scale.steps().contains(&rel)
    }

    /// The pitch nearest `pitch` that is in the scale (itself when snapping is off or it is in).
    pub fn snapped(&self, pitch: u8) -> u8 {
        if !self.snap || self.in_scale(pitch) {
            return pitch;
        }
        (1..12).find_map(|d| [pitch.checked_sub(d), pitch.checked_add(d).filter(|p| *p <= 127)].into_iter().flatten().find(|p| self.in_scale(*p))).unwrap_or(pitch)
    }

    /// `steps` scale degrees above (or below) `pitch`; the pitch itself if the scale is chromatic and steps are semitones.
    pub fn degrees_up(&self, pitch: u8, steps: i32) -> u8 {
        let mut p = self.snapped(pitch) as i32;
        let dir = steps.signum();
        let mut left = steps.abs();
        while left > 0 && (0..=127).contains(&(p + dir)) {
            p += dir;
            if self.in_scale(p as u8) {
                left -= 1;
            }
        }
        p as u8
    }

    /// Spreads the syllables of `text` over the notes from index `from` on, one each; returns how many notes were given a syllable.
    pub fn distribute_lyric(&mut self, from: usize, text: &str) -> usize {
        self.sort();
        let parts: Vec<&str> = text.split(|c: char| c.is_whitespace() || c == '-' || c == '/').filter(|p| Syllable::parse(p).is_some()).collect();
        let mut n = 0;
        for (note, part) in self.notes.iter_mut().skip(from).zip(parts) {
            note.text = part.to_string();
            n += 1;
        }
        n
    }

    /// The harmony notes a voice would add for `intervals` (semitones, or the scale's third and fifth when `degrees` are used): the
    /// ghost notes of the grid, as (start, len, pitch).
    pub fn ghosts(&self, harmony: [Option<i32>; 2]) -> Vec<(f32, f32, u8)> {
        let mut out = Vec::new();
        for n in &self.notes {
            for iv in harmony.iter().flatten() {
                let pitch = match *iv {
                    4 => self.degrees_up(n.pitch, 2),
                    7 => self.degrees_up(n.pitch, 4),
                    d => (n.pitch as i32 + d).clamp(0, 127) as u8,
                };
                out.push((n.start, n.len, pitch));
            }
        }
        out
    }

    /// The notes of a flow for `bars` bars around `center`: the genre's rhythm, and pitches that walk through the scale, longer notes
    /// landing on the chord notes (root, third, fifth). The same seed gives the same flow.
    pub fn generate(&mut self, genre: &str, bars: u32, center: u8, seed: u32) {
        let mut s = seed | 1;
        self.bars = bars.clamp(1, 16);
        self.notes.clear();
        let mut pitch = self.snapped(center);
        let mut place = |me: &mut Score, start: f32, len: f32, rnd: &mut u32| {
            let len = len.min(me.beats() - start);
            if len < 0.05 {
                return;
            }
            let r = lcg(rnd) % 10;
            let step = match r {
                0..=2 => 0,
                3..=5 => 1,
                6..=7 => -1,
                8 => 2,
                _ => -2,
            };
            pitch = me.degrees_up(pitch, step);
            // keep within an octave of the centre
            if pitch as i32 > center as i32 + 9 {
                pitch = me.degrees_up(pitch, -2);
            } else if (pitch as i32) < center as i32 - 9 {
                pitch = me.degrees_up(pitch, 2);
            }
            if len >= 1.0 {
                // long notes rest on a chord note: the root, the third or the fifth of the scale
                let root = me.snapped(center);
                let target = [root, me.degrees_up(root, 2), me.degrees_up(root, 4)][(lcg(rnd) % 3) as usize];
                let near = (0..3).map(|k| [root, me.degrees_up(root, 2), me.degrees_up(root, 4)][k]).min_by_key(|c| (*c as i32 - pitch as i32).abs()).unwrap_or(target);
                pitch = near;
            }
            me.notes.push(ScoreNote { start, len, pitch, vel: 0.85, text: String::new() });
        };
        for bar in 0..self.bars {
            let b = bar as f32 * 4.0;
            let hits: Vec<(f32, f32)> = match genre {
                "Ballad" => vec![(0.0, 1.5), (1.5, 1.0), (2.5, 1.5)],
                "Reggaeton" => vec![(0.0, 0.75), (0.75, 0.75), (1.5, 0.5), (2.0, 0.75), (2.75, 0.75), (3.5, 0.5)],
                "Rap" => {
                    let mut v = Vec::new();
                    let mut t = 0.0;
                    while t < 4.0 {
                        let long = lcg(&mut s).is_multiple_of(4);
                        let l = (if long { 0.5f32 } else { 0.25 }).min(4.0 - t);
                        if !lcg(&mut s).is_multiple_of(5) {
                            v.push((t, l * 0.9));
                        }
                        t += l;
                    }
                    v
                }
                "Trap" => {
                    let mut v = Vec::new();
                    let mut t = 0.0;
                    while t < 4.0 {
                        let triplet = lcg(&mut s).is_multiple_of(3);
                        let l = if triplet { 1.0 / 3.0 } else { 0.5 };
                        let n = if triplet { 3 } else { 1 };
                        for k in 0..n {
                            if t + l * k as f32 + 0.01 < 4.0 {
                                v.push((t + l * k as f32, l * 0.85));
                            }
                        }
                        t += l * n as f32;
                    }
                    v
                }
                _ => {
                    // Pop: eighth notes with a rest or a held note now and then
                    let mut v = Vec::new();
                    let mut t = 0.0;
                    while t < 4.0 {
                        let hold = lcg(&mut s).is_multiple_of(5);
                        let l = if hold { 1.0 } else { 0.5 };
                        if t + l <= 4.0 + 0.01 && !lcg(&mut s).is_multiple_of(6) {
                            v.push((t, l * 0.95));
                        }
                        t += l;
                    }
                    v
                }
            };
            for (start, len) in hits {
                place(self, b + start, len, &mut s);
            }
        }
        self.sort();
    }

    pub fn to_text(&self) -> String {
        let mut t = format!("# Eros Voice score\nformat = 1\nbars = {}\nscale = {}\nscale_root = {}\nsnap = {}\n", self.bars, self.scale.name(), self.scale_root, self.snap);
        for n in &self.notes {
            t += &format!("note = {} {} {} {} {}\n", n.start, n.len, n.pitch, n.vel, n.text);
        }
        t
    }

    pub fn from_text(text: &str) -> (Score, usize) {
        let mut sc = Score::default();
        let mut skipped = 0;
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            let ok = l.split_once('=').is_some_and(|(k, v)| {
                let v = v.trim();
                match k.trim() {
                    "format" => true,
                    "bars" => v.parse().map(|b: u32| sc.bars = b.clamp(1, 64)).is_ok(),
                    "scale" => Scale::of(v).map(|s| sc.scale = s).is_some(),
                    "scale_root" => v.parse().map(|b: u8| sc.scale_root = b % 12).is_ok(),
                    "snap" => v.parse().map(|b| sc.snap = b).is_ok(),
                    "note" => {
                        let mut it = v.splitn(5, ' ');
                        let f = |s: Option<&str>| s.and_then(|x| x.parse::<f32>().ok());
                        match (f(it.next()), f(it.next()), f(it.next()), f(it.next())) {
                            (Some(start), Some(len), Some(p), Some(vel)) if start >= 0.0 && len > 0.0 => {
                                sc.notes.push(ScoreNote { start, len, pitch: p.clamp(0.0, 127.0) as u8, vel: vel.clamp(0.0, 1.0), text: it.next().unwrap_or("").trim().into() });
                                true
                            }
                            _ => false,
                        }
                    }
                    _ => false,
                }
            });
            if !ok {
                skipped += 1;
            }
        }
        sc.sort();
        (sc, skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_minor() -> Score {
        Score { scale: Scale::Minor, scale_root: 9, snap: true, ..Score::default() }
    }

    #[test]
    fn pitches_snap_to_the_scale_and_degrees_walk_through_it() {
        let s = a_minor();
        assert!(s.in_scale(57) && s.in_scale(60) && !s.in_scale(61));
        assert_eq!(s.snapped(61), 60, "C# is not in A minor: the nearest note below is picked first");
        assert_eq!(s.snapped(57), 57);
        assert_eq!(s.degrees_up(57, 2), 60, "a third above A is C");
        assert_eq!(s.degrees_up(57, 4), 64, "a fifth above A is E");
        assert_eq!(s.degrees_up(60, -2), 57);
        let off = Score { snap: false, ..a_minor() };
        assert_eq!(off.snapped(61), 61);
    }

    #[test]
    fn a_lyric_spreads_over_the_notes_from_where_it_was_typed() {
        let mut s = a_minor();
        for i in 0..5 {
            s.notes.push(ScoreNote { start: i as f32, len: 1.0, pitch: 57, vel: 0.8, text: String::new() });
        }
        assert_eq!(s.distribute_lyric(1, "la-la mi"), 3);
        let t: Vec<&str> = s.notes.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(t, vec!["", "la", "la", "mi", ""]);
        assert_eq!(s.distribute_lyric(4, "ra ba"), 1, "only the notes that are there get one");
    }

    #[test]
    fn a_flow_makes_notes_in_the_scale_and_the_same_seed_the_same_flow() {
        for g in FLOWS {
            let mut s = a_minor();
            s.generate(g, 4, 60, 7);
            assert!(s.notes.len() >= 8, "{g}: {} notes", s.notes.len());
            assert!(s.notes.iter().all(|n| s.in_scale(n.pitch) && (n.pitch as i32 - 60).abs() <= 14), "{g} leaves the scale or the range");
            assert!(s.notes.iter().all(|n| n.start >= 0.0 && n.start + n.len <= s.beats() + 0.01 && n.len > 0.0), "{g} leaves the bars");
            let mut t = a_minor();
            t.generate(g, 4, 60, 7);
            assert_eq!(s, t);
        }
        let (mut a, mut b) = (a_minor(), a_minor());
        a.generate("Rap", 4, 60, 1);
        b.generate("Rap", 4, 60, 2);
        assert_ne!(a.notes, b.notes);
        // The genres differ: a ballad is few long notes, rap many short ones.
        let (mut ballad, mut rap) = (a_minor(), a_minor());
        ballad.generate("Ballad", 4, 60, 3);
        rap.generate("Rap", 4, 60, 3);
        assert!(rap.notes.len() > 2 * ballad.notes.len());
    }

    #[test]
    fn ghost_notes_follow_the_scale_and_the_score_round_trips_as_text() {
        let mut s = a_minor();
        s.notes.push(ScoreNote { start: 0.0, len: 1.0, pitch: 57, vel: 0.8, text: "la".into() });
        s.notes.push(ScoreNote { start: 1.5, len: 0.5, pitch: 62, vel: 0.6, text: String::new() });
        let g = s.ghosts([Some(4), Some(7)]);
        assert_eq!(g.len(), 4);
        assert_eq!((g[0].2, g[1].2), (60, 64), "the third and fifth of A minor");
        assert_eq!(s.ghosts([Some(12), None])[0].2, 69);
        assert_eq!(s.ghosts([Some(-12), None])[0].2, 45);
        let (back, skipped) = Score::from_text(&s.to_text());
        assert_eq!((skipped, &back), (0, &s));
        let (junk, skipped) = Score::from_text("note = 1 2\nnote = x\nbars = 3\nwhat = 1\n");
        assert_eq!((junk.notes.len(), junk.bars, skipped), (0, 3, 3));
    }
}
