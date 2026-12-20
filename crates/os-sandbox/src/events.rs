// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! The calls the engine makes on an instrument or effect (`os_engine::Instrument`, `HostedEffect`), as bytes that
//! travel with the audio block and are replayed on the real plugin in the helper before it processes the block.
//! Each carries the frame offset the engine gave it, so timing is the same as in process.

use os_engine::{NoteLevels, TransportInfo};

/// One call. (Offsets are kept beside it, see [`Timed`].)
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    NoteOn { key: u8, velocity: f32 },
    NoteOff { key: u8 },
    NoteOnFrom { key: u8, velocity: f32, start: f32 },
    NoteStart { key: u8, velocity: f32, start: f32, levels: NoteLevels },
    Choke { key: u8 },
    VoiceStart { key: u8, velocity: f32, start: f32, end: f32, levels: NoteLevels, voice: u32 },
    VoiceGain { voice: u32, gain: f32 },
    VoiceChoke { key: u8, voice: u32 },
    Tune { key: u8, semitones: f32 },
    BendRange(u32),
    /// Automation: parameter `index` (its place in the plugin's list), normalized value.
    Param { index: u32, value: f64 },
    Midi([u8; 3]),
    Transport(TransportInfo),
    Reset,
}

/// An event and the frame it is for (0 for the ones that are not about a moment).
pub type Timed = (u32, Ev);

fn f32s(b: &mut Vec<u8>, v: &[f32]) {
    for x in v {
        b.extend_from_slice(&x.to_le_bytes());
    }
}

fn levels(b: &mut Vec<u8>, l: &NoteLevels) {
    f32s(b, &[l.pan, l.mod_x, l.mod_y]);
    b.push(l.channel);
    b.push(l.reverse as u8);
}

/// Appends `(offset, ev)` to `out`.
pub fn encode(out: &mut Vec<u8>, offset: u32, ev: &Ev) {
    let tag = |out: &mut Vec<u8>, t: u8| {
        out.push(t);
        out.extend_from_slice(&offset.to_le_bytes());
    };
    match ev {
        Ev::NoteOn { key, velocity } => {
            tag(out, 1);
            out.push(*key);
            f32s(out, &[*velocity]);
        }
        Ev::NoteOff { key } => {
            tag(out, 2);
            out.push(*key);
        }
        Ev::NoteOnFrom { key, velocity, start } => {
            tag(out, 3);
            out.push(*key);
            f32s(out, &[*velocity, *start]);
        }
        Ev::NoteStart { key, velocity, start, levels: l } => {
            tag(out, 4);
            out.push(*key);
            f32s(out, &[*velocity, *start]);
            levels(out, l);
        }
        Ev::Choke { key } => {
            tag(out, 5);
            out.push(*key);
        }
        Ev::VoiceStart { key, velocity, start, end, levels: l, voice } => {
            tag(out, 6);
            out.push(*key);
            f32s(out, &[*velocity, *start, *end]);
            levels(out, l);
            out.extend_from_slice(&voice.to_le_bytes());
        }
        Ev::VoiceGain { voice, gain } => {
            tag(out, 7);
            out.extend_from_slice(&voice.to_le_bytes());
            f32s(out, &[*gain]);
        }
        Ev::VoiceChoke { key, voice } => {
            tag(out, 8);
            out.push(*key);
            out.extend_from_slice(&voice.to_le_bytes());
        }
        Ev::Tune { key, semitones } => {
            tag(out, 9);
            out.push(*key);
            f32s(out, &[*semitones]);
        }
        Ev::BendRange(r) => {
            tag(out, 10);
            out.extend_from_slice(&r.to_le_bytes());
        }
        Ev::Param { index, value } => {
            tag(out, 11);
            out.extend_from_slice(&index.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        Ev::Midi(d) => {
            tag(out, 12);
            out.extend_from_slice(d);
        }
        Ev::Transport(t) => {
            tag(out, 13);
            out.push(t.playing as u8);
            for v in [t.tempo, t.beats, t.bar_start] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&t.frame.to_le_bytes());
            out.extend_from_slice(&t.bar.to_le_bytes());
            out.extend_from_slice(&t.numerator.to_le_bytes());
            out.extend_from_slice(&t.denominator.to_le_bytes());
            match t.looping {
                Some((a, b)) => {
                    out.push(1);
                    out.extend_from_slice(&a.to_le_bytes());
                    out.extend_from_slice(&b.to_le_bytes());
                }
                None => out.push(0),
            }
        }
        Ev::Reset => tag(out, 14),
    }
}

struct Rd<'a>(&'a [u8]);

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn i32(&mut self) -> Option<i32> {
        Some(self.u32()? as i32)
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.u32()?))
    }
    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_bits(self.u64()?))
    }
    fn levels(&mut self) -> Option<NoteLevels> {
        Some(NoteLevels { pan: self.f32()?, mod_x: self.f32()?, mod_y: self.f32()?, channel: self.u8()? & 15, reverse: self.u8()? != 0 })
    }
}

/// Every event in `bytes`, in order. A malformed tail (a hostile or broken sender) ends the list: what was read stays.
pub fn decode(bytes: &[u8]) -> Vec<Timed> {
    let mut r = Rd(bytes);
    let mut out = Vec::new();
    while let Some(e) = one(&mut r) {
        out.push(e);
    }
    out
}

fn one(r: &mut Rd) -> Option<Timed> {
    let t = r.u8()?;
    let offset = r.u32()?;
    let ev = match t {
        1 => Ev::NoteOn { key: r.u8()?, velocity: r.f32()? },
        2 => Ev::NoteOff { key: r.u8()? },
        3 => Ev::NoteOnFrom { key: r.u8()?, velocity: r.f32()?, start: r.f32()? },
        4 => Ev::NoteStart { key: r.u8()?, velocity: r.f32()?, start: r.f32()?, levels: r.levels()? },
        5 => Ev::Choke { key: r.u8()? },
        6 => Ev::VoiceStart { key: r.u8()?, velocity: r.f32()?, start: r.f32()?, end: r.f32()?, levels: r.levels()?, voice: r.u32()? },
        7 => Ev::VoiceGain { voice: r.u32()?, gain: r.f32()? },
        8 => Ev::VoiceChoke { key: r.u8()?, voice: r.u32()? },
        9 => Ev::Tune { key: r.u8()?, semitones: r.f32()? },
        10 => Ev::BendRange(r.u32()?),
        11 => Ev::Param { index: r.u32()?, value: r.f64()? },
        12 => Ev::Midi(r.take(3)?.try_into().ok()?),
        13 => {
            let playing = r.u8()? != 0;
            let (tempo, beats, bar_start) = (r.f64()?, r.f64()?, r.f64()?);
            let frame = r.u64()?;
            let bar = r.i32()?;
            let (numerator, denominator) = (r.u16()?, r.u16()?);
            let looping = if r.u8()? != 0 { Some((r.f64()?, r.f64()?)) } else { None };
            Ev::Transport(TransportInfo { playing, tempo, frame, beats, bar_start, bar, numerator, denominator, looping })
        }
        14 => Ev::Reset,
        _ => return None,
    };
    Some((offset, ev))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Timed> {
        let l = NoteLevels { pan: -0.5, mod_x: 0.25, mod_y: -1.0, channel: 3, reverse: true };
        vec![
            (0, Ev::NoteOn { key: 60, velocity: 0.8 }),
            (10, Ev::NoteOff { key: 60 }),
            (11, Ev::NoteOnFrom { key: 61, velocity: 1.0, start: 0.25 }),
            (12, Ev::NoteStart { key: 62, velocity: 0.5, start: 0.5, levels: l }),
            (13, Ev::Choke { key: 62 }),
            (14, Ev::VoiceStart { key: 63, velocity: 0.1, start: 0.0, end: 1.0, levels: l, voice: 99 }),
            (15, Ev::VoiceGain { voice: 99, gain: 0.5 }),
            (16, Ev::VoiceChoke { key: 63, voice: 99 }),
            (17, Ev::Tune { key: 64, semitones: -2.5 }),
            (0, Ev::BendRange(12)),
            (400, Ev::Param { index: 5, value: 0.125 }),
            (3, Ev::Midi([0xE0, 0, 64])),
            (0, Ev::Transport(TransportInfo { playing: true, tempo: 128.5, frame: 123_456_789, beats: 17.25, bar_start: 16.0, bar: 4, numerator: 7, denominator: 8, looping: Some((0.0, 16.0)) })),
            (0, Ev::Transport(TransportInfo { playing: false, tempo: 90.0, frame: 0, beats: 0.0, bar_start: 0.0, bar: 0, numerator: 4, denominator: 4, looping: None })),
            (0, Ev::Reset),
        ]
    }

    #[test]
    fn every_call_survives_the_bytes() {
        let mut b = Vec::new();
        for (o, e) in &all() {
            encode(&mut b, *o, e);
        }
        assert_eq!(decode(&b), all());
    }

    #[test]
    fn a_broken_tail_ends_the_list_and_keeps_what_was_read() {
        let mut b = Vec::new();
        for (o, e) in all().iter().take(3) {
            encode(&mut b, *o, e);
        }
        let good = decode(&b);
        let mut cut = b.clone();
        cut.truncate(cut.len() - 2);
        assert_eq!(decode(&cut), good[..2]);
        b.extend_from_slice(&[200, 1, 2]);
        assert_eq!(decode(&b), good);
        assert!(decode(&[]).is_empty());
        // The channel byte of a note's levels is limited to MIDI channels.
        let mut c = Vec::new();
        encode(&mut c, 0, &Ev::NoteStart { key: 1, velocity: 1.0, start: 0.0, levels: NoteLevels { channel: 200, ..Default::default() } });
        match &decode(&c)[0].1 {
            Ev::NoteStart { levels, .. } => assert!(levels.channel <= 15),
            _ => unreachable!(),
        }
    }
}
