// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Bass's editor: the cards of `os_panel`'s knob and stepper window (Linux and macOS; Windows hosts show the
//! host's own parameter view).

use os_panel::{Layout, Section};

use crate::BassParams;

pub type BassEditor = os_panel::PanelEditor<BassParams>;

/// The cards, left to right, top to bottom: (row, left, title, controls).
const SECTIONS: &[Section] = &[
    (0, 10.0, "MODE AND OUTPUT", &[("mode", "Engine"), ("gain", "Gain"), ("xover", "Sub xover"), ("drive", "Drive"), ("drivetype", "Type")]),
    (0, 340.0, "GLIDE", &[("glide", "Time"), ("glidemode", "Mode"), ("glidecurve", "Curve")]),
    (0, 550.0, "AMP ENVELOPE", &[("aa", "A"), ("ad", "D"), ("as", "S"), ("ar", "R")]),
    (
        1,
        10.0,
        "808 ENGINE",
        &[("pitch", "Drop"), ("pdecay", "Decay"), ("pcurve", "Curve"), ("tone", "Tone"), ("sub2", "2nd"), ("sub3", "3rd"), ("click", "Click"), ("clicktone", "Click tone")],
    ),
    (1, 530.0, "LOG DRUM ENGINE", &[("ratio", "Ratio"), ("knock", "Knock"), ("kdecay", "Knock dec"), ("weight", "Sub"), ("body", "Body")]),
    (2, 10.0, "BASS OSCILLATORS", &[("shape1", "Osc 1"), ("shape2", "Osc 2"), ("level2", "Osc 2 lvl"), ("semi2", "Semi"), ("detune2", "Detune"), ("pw", "Width")]),
    (2, 400.0, "UNISON AND SUB", &[("unison", "Voices"), ("unidet", "Detune"), ("spread", "Spread"), ("sublvl", "Sub")]),
    (3, 10.0, "FILTER", &[("filter", "Type"), ("cutoff", "Cutoff"), ("reso", "Reso"), ("fenvamt", "Env"), ("keytrk", "Key")]),
    (3, 340.0, "FILTER ENVELOPE", &[("fa", "A"), ("fd", "D"), ("fs", "S"), ("fr", "R")]),
];

pub static LAYOUT: Layout = Layout { size: (850, 544), title: "EROS BASS", rows: &[44.0, 168.0, 292.0, 416.0], sections: SECTIONS };

pub fn new(params: std::sync::Arc<BassParams>) -> BassEditor {
    BassEditor::new(params, &LAYOUT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parameter_has_a_control_and_the_cards_fit() {
        assert_eq!(os_panel::layout_problems(&LAYOUT, &BassParams::default()), Vec::<String>::new());
    }

    /// Writes the picture to `$EROS_BASS_PPM` (a look at it by eye).
    #[test]
    fn the_picture_can_be_saved() {
        let Some(path) = std::env::var_os("EROS_BASS_PPM") else { return };
        let px = os_panel::picture(&LAYOUT, &BassParams::default());
        let mut ppm = format!("P6\n{} {}\n255\n", LAYOUT.size.0, LAYOUT.size.1).into_bytes();
        ppm.extend(px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
        std::fs::write(path, ppm).unwrap();
    }
}
