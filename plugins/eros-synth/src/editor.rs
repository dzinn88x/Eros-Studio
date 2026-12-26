// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Synth's editor: the cards of `os_panel`'s knob and stepper window (Linux and macOS; Windows hosts show the
//! host's own parameter view).

use os_panel::{Layout, Section};

use crate::SynthParams;

pub type SynthEditor = os_panel::PanelEditor<SynthParams>;

/// The cards, left to right, top to bottom: (row, left, title, controls).
const SECTIONS: &[Section] = &[
    (0, 10.0, "OSCILLATOR 1", &[("wave1", "Wave"), ("level1", "Level"), ("semi1", "Semi"), ("cents1", "Fine"), ("pw", "Width")]),
    (0, 340.0, "OSCILLATOR 2", &[("wave2", "Wave"), ("level2", "Level"), ("semi2", "Semi"), ("cents2", "Fine"), ("fm", "FM")]),
    (0, 670.0, "OUTPUT", &[("glide", "Glide"), ("gain", "Gain")]),
    (1, 10.0, "UNISON AND NOISE", &[("unison", "Voices"), ("detune", "Detune"), ("spread", "Spread"), ("noise", "Noise"), ("noiselvl", "Level")]),
    (
        1,
        340.0,
        "FILTER",
        &[("filter", "Type"), ("cutoff", "Cutoff"), ("reso", "Reso"), ("fenvamt", "Env"), ("keytrk", "Key"), ("vowel", "Vowel")],
    ),
    (2, 10.0, "AMP ENVELOPE", &[("aa", "A"), ("ad", "D"), ("as", "S"), ("ar", "R")]),
    (2, 280.0, "FILTER ENVELOPE", &[("fa", "A"), ("fd", "D"), ("fs", "S"), ("fr", "R")]),
    (2, 550.0, "LFO", &[("lfoshp", "Shape"), ("lforate", "Rate"), ("lfodpt", "Depth"), ("lfodst", "To")]),
];

pub static LAYOUT: Layout = Layout { size: (820, 412), title: "EROS SYNTH", rows: &[44.0, 168.0, 292.0], sections: SECTIONS };

pub fn new(params: std::sync::Arc<SynthParams>) -> SynthEditor {
    SynthEditor::new(params, &LAYOUT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parameter_has_a_control_and_the_cards_fit() {
        assert_eq!(os_panel::layout_problems(&LAYOUT, &SynthParams::default()), Vec::<String>::new());
    }

    /// Writes the picture to `$EROS_SYNTH_PNG` as a PPM (a look at it by eye).
    #[test]
    fn the_picture_can_be_saved() {
        let Some(path) = std::env::var_os("EROS_SYNTH_PNG") else { return };
        let px = os_panel::picture(&LAYOUT, &SynthParams::default());
        let mut ppm = format!("P6\n{} {}\n255\n", LAYOUT.size.0, LAYOUT.size.1).into_bytes();
        ppm.extend(px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
        std::fs::write(path, ppm).unwrap();
    }
}
