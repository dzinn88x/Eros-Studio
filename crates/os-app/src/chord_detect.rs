// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Chord names for a set of keys, with inversions and extended chords (Eros Studio's own rule, not FL's): the piano
//! roll's Detect chords names the chords it marks with it.
//!
//! The pitch classes of the keys are matched exactly against a table of chord shapes (triads, suspended, sixth, seventh,
//! added-note and ninth chords, and the seventh chords without their fifth) over each pitch class as a root. When the
//! lowest key is a root some shape fits, that is the name ("Cmaj7"). Otherwise the first fitting shape of another root
//! names it over its bass ("C/E", an inversion). Fewer than three different pitch classes make no chord, and neither do
//! sets no shape fits.

/// A chord shape: its intervals above the root as a bit set (bit `n` = `n` semitones), and the suffix of its name.
/// Earlier shapes win when two fit the same set over different roots (a sixth chord over its relative minor seventh).
const SHAPES: &[(u16, &str)] = &[
    (0b0000_1001_0001, ""),          // 0 4 7
    (0b0000_1000_1001, "m"),         // 0 3 7
    (0b0000_0100_1001, "dim"),       // 0 3 6
    (0b0001_0001_0001, "aug"),       // 0 4 8
    (0b0000_1000_0101, "sus2"),      // 0 2 7
    (0b0000_1010_0001, "sus4"),      // 0 5 7
    (0b0010_1001_0001, "6"),         // 0 4 7 9
    (0b0010_1000_1001, "m6"),        // 0 3 7 9
    (0b0100_1001_0001, "7"),         // 0 4 7 10
    (0b1000_1001_0001, "maj7"),      // 0 4 7 11
    (0b0100_1000_1001, "m7"),        // 0 3 7 10
    (0b1000_1000_1001, "m(maj7)"),   // 0 3 7 11
    (0b0010_0100_1001, "dim7"),      // 0 3 6 9
    (0b0100_0100_1001, "m7b5"),      // 0 3 6 10
    (0b0100_1010_0001, "7sus4"),     // 0 5 7 10
    (0b0100_0101_0001, "7b5"),       // 0 4 6 10
    (0b0101_0001_0001, "7#5"),       // 0 4 8 10
    (0b0000_1001_0101, "add9"),      // 0 2 4 7
    (0b0000_1000_1101, "madd9"),     // 0 2 3 7
    (0b0000_1011_0001, "add11"),     // 0 4 5 7
    (0b0010_1001_0101, "6/9"),       // 0 2 4 7 9
    (0b0100_1001_0101, "9"),         // 0 2 4 7 10
    (0b1000_1001_0101, "maj9"),      // 0 2 4 7 11
    (0b0100_1000_1101, "m9"),        // 0 2 3 7 10
    (0b0100_1001_0011, "7b9"),       // 0 1 4 7 10
    (0b0100_1001_1001, "7#9"),       // 0 3 4 7 10
    (0b0100_0001_0001, "7 (no5)"),   // 0 4 10
    (0b1000_0001_0001, "maj7 (no5)"), // 0 4 11
    (0b0100_0000_1001, "m7 (no5)"),  // 0 3 10
];

/// The name of the chord the keys make, or None: see the module docs.
pub fn name(keys: &[i32]) -> Option<String> {
    let mut set = 0u16;
    for k in keys {
        set |= 1 << k.rem_euclid(12);
    }
    if set.count_ones() < 3 {
        return None;
    }
    let bass = keys.iter().min()?.rem_euclid(12) as u32;
    let rotate = |root: u32| ((set >> root) | (set << (12 - root))) & 0x0FFF;
    let fit = |root: u32| SHAPES.iter().position(|&(shape, _)| shape == rotate(root));
    let label = |root: u32, shape: usize| {
        let base = format!("{}{}", os_model::NOTE_NAMES[root as usize], SHAPES[shape].1);
        if root == bass { base } else { format!("{base}/{}", os_model::NOTE_NAMES[bass as usize]) }
    };
    if let Some(shape) = fit(bass) {
        return Some(label(bass, shape));
    }
    (0..12u32).filter(|&r| set & (1 << r) != 0).filter_map(|r| fit(r).map(|s| (s, r))).min().map(|(s, r)| label(r, s))
}

#[cfg(test)]
mod tests {
    use super::name;

    #[test]
    fn triads_and_their_inversions() {
        assert_eq!(name(&[60, 64, 67]).as_deref(), Some("C"));
        assert_eq!(name(&[60, 63, 67]).as_deref(), Some("Cm"));
        assert_eq!(name(&[64, 67, 72]).as_deref(), Some("C/E"), "first inversion");
        assert_eq!(name(&[55, 60, 64]).as_deref(), Some("C/G"), "second inversion");
        assert_eq!(name(&[57, 60, 64]).as_deref(), Some("Am"));
        assert_eq!(name(&[60, 64, 69]).as_deref(), Some("Am/C"), "A minor over its third");
    }

    #[test]
    fn suspended_added_and_seventh_chords() {
        assert_eq!(name(&[60, 65, 67]).as_deref(), Some("Csus4"));
        assert_eq!(name(&[60, 62, 67]).as_deref(), Some("Csus2"));
        assert_eq!(name(&[60, 64, 67, 74]).as_deref(), Some("Cadd9"));
        assert_eq!(name(&[60, 64, 67, 70]).as_deref(), Some("C7"));
        assert_eq!(name(&[60, 64, 67, 71]).as_deref(), Some("Cmaj7"));
        assert_eq!(name(&[60, 63, 67, 70]).as_deref(), Some("Cm7"));
        assert_eq!(name(&[60, 64, 67, 69]).as_deref(), Some("C6"));
        assert_eq!(name(&[57, 60, 64, 67]).as_deref(), Some("Am7"), "the bass decides between C6 and Am7");
        assert_eq!(name(&[60, 64, 67, 70, 74]).as_deref(), Some("C9"));
        assert_eq!(name(&[60, 64, 70]).as_deref(), Some("C7 (no5)"));
        assert_eq!(name(&[64, 67, 70, 72]).as_deref(), Some("C7/E"), "an inverted seventh");
    }

    #[test]
    fn not_a_chord() {
        assert_eq!(name(&[60, 67]), None, "two pitch classes");
        assert_eq!(name(&[60, 72, 84]), None, "one pitch class");
        assert_eq!(name(&[60, 61, 62, 63, 64]), None, "a cluster");
    }
}
