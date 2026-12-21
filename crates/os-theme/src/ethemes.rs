// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Eros Studio's own theme file, `.ethemes` (TOML), and the `.flstheme` text a theme is kept as.
//!
//! The file says what a `.flstheme` says, in readable form: the surface adjustment, the key colours, the meter
//! gradient, the waveform gradient, the clip note colours, the grid lines and the workspace picture, plus the skin
//! (shape language) it goes with. Colours are `#rrggbb` (an `#rrggbbaa` is read; the alpha is not kept, a theme's colours
//! are opaque). Eros Studio reads a theme as a `FlTheme`, so a `.ethemes` file is read into one, and any applied theme
//! (a `.flstheme` too) is written out as one.
//!
//! ```toml
//! format = 1
//! [theme]
//! name = "Eros Obsidian"
//! skin = "Lemon"            # optional: "Lemon" or "Citrus", the shapes the colours were made for
//! [surface]                 # FL's Hue / Saturation / Lightness / Contrast, and Text
//! hue = -20
//! [colors]
//! selected = "#ff2e4c"      # the accent
//! highlight = "#d92682"
//! text = "#f1f5f9"
//! meters = ["#...", ...]    # the meter gradient (up to 6)
//! [background]
//! mode = 2
//! color = "#0e1015"
//! picture = "wood.png"      # a relative path is the file's folder's
//! ```

use crate::fl::{FlTheme, Surface};
use crate::{Color, Design};
use toml::{Table, Value};

/// The newest `format` this build reads.
pub const FORMAT: i64 = 1;

fn rgb_int(c: Color) -> u32 {
    u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)
}

fn colorref(c: Color) -> u32 {
    u32::from(c.r) | u32::from(c.g) << 8 | u32::from(c.b) << 16
}

impl FlTheme {
    /// The `.flstheme` text of this theme (what `FlTheme::parse` reads back).
    pub fn to_flstheme(&self) -> String {
        let mut s = String::new();
        let mut line = |k: &str, v: String| {
            s.push_str(k);
            s.push('=');
            s.push_str(&v);
            s.push('\n');
        };
        let f = |v: f32| format!("{}", v.round() as i64);
        line("Hue", f(self.surface.hue));
        line("Saturation", f(self.surface.saturation));
        line("Lightness", f(self.surface.lightness));
        line("Contrast", f(self.surface.contrast));
        line("Text", f(self.text));
        if let Some(c) = self.selected {
            line("Selected", rgb_int(c).to_string());
        }
        for (k, c) in [("Highlight", self.highlight), ("Mute", self.mute), ("Option", self.option), ("StepEven", self.step_even), ("StepOdd", self.step_odd)] {
            if let Some(c) = c {
                line(k, colorref(c).to_string());
            }
        }
        line("Lightmode", "1".into());
        line("OverrideClips", u8::from(self.override_clips).to_string());
        if let Some(c) = self.text_color {
            line("TextColor", rgb_int(c).to_string());
        }
        for (i, c) in self.meters.iter().enumerate() {
            line(&format!("Meter{i}"), colorref(*c).to_string());
        }
        for (i, (pos, c)) in self.waves.iter().enumerate().take(6) {
            line(&format!("WaveSpc{i}"), format!("{}", pos));
            line(&format!("WaveClr{i}"), colorref(*c).to_string());
        }
        for (i, c) in self.note_colors.iter().enumerate() {
            line(&format!("NoteColor{i}"), colorref(*c).to_string());
        }
        for (p, g) in [("PR", self.pr_grid), ("PL", self.pl_grid), ("EE", self.ee_grid)] {
            line(&format!("{p}Gridback"), colorref(g.0).to_string());
            line(&format!("{p}GridCustom"), u8::from(g.1).to_string());
            line(&format!("{p}GridContrast"), f(g.2));
        }
        line("BackMode", self.back_mode.to_string());
        if let Some(c) = self.back_color {
            line("BackColor", colorref(c).to_string());
        }
        if !self.back_picture.is_empty() {
            line("BackPicFilename", self.back_picture.clone());
        }
        if let Some(d) = self.colors {
            line(crate::fl::COLORS_KEY, d.name().to_string());
        }
        s
    }

    /// This theme as a `.ethemes` file named `name`.
    pub fn to_ethemes(&self, name: &str) -> String {
        let hex = |c: Color| Value::String(Color::rgb(rgb_int(c)).to_string());
        let num = |v: f32| Value::Float(f64::from(v.round()));
        let mut t = Table::new();
        t.insert("format".into(), Value::Integer(FORMAT));
        let mut th = Table::new();
        th.insert("name".into(), Value::String(name.into()));
        if let Some(d) = self.colors {
            th.insert("skin".into(), Value::String(d.name().into()));
        }
        t.insert("theme".into(), Value::Table(th));
        let mut su = Table::new();
        for (k, v) in [("hue", self.surface.hue), ("saturation", self.surface.saturation), ("lightness", self.surface.lightness), ("contrast", self.surface.contrast), ("text", self.text)] {
            su.insert(k.into(), num(v));
        }
        t.insert("surface".into(), Value::Table(su));
        let mut co = Table::new();
        for (k, c) in [
            ("selected", self.selected),
            ("highlight", self.highlight),
            ("mute", self.mute),
            ("option", self.option),
            ("step_even", self.step_even),
            ("step_odd", self.step_odd),
            ("text", self.text_color),
        ] {
            if let Some(c) = c {
                co.insert(k.into(), hex(c));
            }
        }
        co.insert("override_clips".into(), Value::Boolean(self.override_clips));
        if !self.meters.is_empty() {
            co.insert("meters".into(), Value::Array(self.meters.iter().map(|&c| hex(c)).collect()));
        }
        if !self.note_colors.is_empty() {
            co.insert("note_colors".into(), Value::Array(self.note_colors.iter().map(|&c| hex(c)).collect()));
        }
        if !self.waves.is_empty() {
            let w = self.waves.iter().map(|&(p, c)| Value::Array(vec![Value::Float(f64::from(p)), hex(c)])).collect();
            co.insert("waves".into(), Value::Array(w));
        }
        t.insert("colors".into(), Value::Table(co));
        let mut gr = Table::new();
        for (k, g) in [("piano_roll", self.pr_grid), ("playlist", self.pl_grid), ("event_editor", self.ee_grid)] {
            let mut x = Table::new();
            x.insert("color".into(), hex(g.0));
            x.insert("custom".into(), Value::Boolean(g.1));
            x.insert("contrast".into(), num(g.2));
            gr.insert(k.into(), Value::Table(x));
        }
        t.insert("grids".into(), Value::Table(gr));
        let mut bg = Table::new();
        bg.insert("mode".into(), Value::Integer(i64::from(self.back_mode)));
        if let Some(c) = self.back_color {
            bg.insert("color".into(), hex(c));
        }
        if !self.back_picture.is_empty() {
            bg.insert("picture".into(), Value::String(self.back_picture.clone()));
        }
        t.insert("background".into(), Value::Table(bg));
        format!("# Eros Studio theme (.ethemes)\n{t}")
    }

    /// Reads a `.ethemes` file: its name (the file's, else `fallback`) and the theme. A key it does not know is
    /// ignored, so newer files still open; a wrong value is an error naming the key.
    pub fn from_ethemes(text: &str, fallback: &str) -> Result<(String, FlTheme), String> {
        let t: Table = text.trim_start_matches('\u{feff}').parse().map_err(|e: toml::de::Error| e.to_string())?;
        if t.get("format").and_then(Value::as_integer).is_some_and(|f| f > FORMAT) {
            return Err("this theme file is from a newer Eros Studio".into());
        }
        let table = |k: &str| t.get(k).and_then(Value::as_table);
        let colour = |v: &Value, what: &str| -> Result<Color, String> {
            let c = v.as_str().and_then(Color::parse).ok_or(format!("{what}: expected \"#rrggbb\""))?;
            Ok(Color::rgb(rgb_int(c)))
        };
        let opt_colour = |tb: Option<&Table>, k: &str| get(tb, k).map(|v| colour(v, k)).transpose();
        let number = |tb: Option<&Table>, k: &str, d: f32| -> Result<f32, String> {
            match get(tb, k) {
                None => Ok(d),
                Some(v) => v.as_float().or_else(|| v.as_integer().map(|i| i as f64)).map(|f| f as f32).ok_or(format!("{k}: expected a number")),
            }
        };
        let list = |tb: Option<&Table>, k: &str| -> Result<Vec<Color>, String> {
            match get(tb, k) {
                None => Ok(Vec::new()),
                Some(v) => v.as_array().ok_or(format!("{k}: expected a list"))?.iter().map(|c| colour(c, k)).collect(),
            }
        };
        let (th, su, co, gr, bg) = (table("theme"), table("surface"), table("colors"), table("grids"), table("background"));
        let name = get(th, "name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).unwrap_or(fallback).to_string();
        let skin = match get(th, "skin").and_then(Value::as_str) {
            None => None,
            Some(s) => Some(Design::parse(s).ok_or(format!("skin: \"{s}\" is neither Lemon nor Citrus"))?),
        };
        let dark = FlTheme::dark();
        let surface = Surface {
            hue: number(su, "hue", 0.0)?,
            saturation: number(su, "saturation", 0.0)?,
            lightness: number(su, "lightness", 0.0)?,
            contrast: number(su, "contrast", 0.0)?,
        };
        let mut waves = Vec::new();
        if let Some(a) = get(co, "waves") {
            for w in a.as_array().ok_or("waves: expected a list")? {
                let (p, c) = match w.as_array().map(Vec::as_slice) {
                    Some([p, c]) => (p.as_float().or_else(|| p.as_integer().map(|i| i as f64)).ok_or("waves: expected [position, \"#rrggbb\"]")?, colour(c, "waves")?),
                    _ => return Err("waves: expected [position, \"#rrggbb\"]".into()),
                };
                waves.push((p as f32, c));
            }
            waves.sort_by(|a, b| a.0.total_cmp(&b.0));
            waves.truncate(6);
        }
        let grid = |k: &str, d: (Color, bool, f32)| -> Result<(Color, bool, f32), String> {
            let x = gr.and_then(|g| g.get(k)).and_then(Value::as_table);
            Ok((opt_colour(x, "color")?.unwrap_or(d.0), get(x, "custom").and_then(Value::as_bool).unwrap_or(d.1), number(x, "contrast", d.2)?))
        };
        let th = FlTheme {
            surface,
            text: number(su, "text", 0.0)?,
            text_color: opt_colour(co, "text")?.or(dark.text_color),
            selected: opt_colour(co, "selected")?.or(dark.selected),
            highlight: opt_colour(co, "highlight")?.or(dark.highlight),
            mute: opt_colour(co, "mute")?.or(dark.mute),
            option: opt_colour(co, "option")?.or(dark.option),
            step_even: opt_colour(co, "step_even")?.or(dark.step_even),
            step_odd: opt_colour(co, "step_odd")?.or(dark.step_odd),
            override_clips: get(co, "override_clips").and_then(Value::as_bool).unwrap_or(false),
            meters: list(co, "meters")?.into_iter().take(6).collect(),
            waves,
            note_colors: list(co, "note_colors")?.into_iter().take(16).collect(),
            pr_grid: grid("piano_roll", dark.pr_grid)?,
            pl_grid: grid("playlist", dark.pl_grid)?,
            ee_grid: grid("event_editor", dark.ee_grid)?,
            back_mode: get(bg, "mode").and_then(Value::as_integer).map_or(dark.back_mode, |m| m as i32),
            back_color: opt_colour(bg, "color")?,
            back_picture: get(bg, "picture").and_then(Value::as_str).unwrap_or("").to_string(),
            colors: skin,
        };
        Ok((name, th))
    }
}

fn get<'a>(tb: Option<&'a Table>, k: &str) -> Option<&'a Value> {
    tb.and_then(|x| x.get(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every built-in theme survives a trip through `.ethemes` and through the `.flstheme` text unchanged.
    #[test]
    fn built_in_themes_round_trip() {
        for (name, text) in crate::presets::PRESETS {
            let th = FlTheme::parse(text);
            let back = FlTheme::from_ethemes(&th.to_ethemes(name), "x").unwrap();
            assert_eq!(back.0, *name);
            assert_eq!(back.1, th, "{name}: .ethemes");
            assert_eq!(FlTheme::parse(&th.to_flstheme()), th, "{name}: .flstheme");
        }
    }

    #[test]
    fn skin_pictures_and_odd_files() {
        let mut th = FlTheme::parse(crate::presets::text("Eros Obsidian").unwrap());
        th.back_picture = "metal.png".into();
        th.colors = Some(Design::Lemon);
        assert_eq!(FlTheme::from_ethemes(&th.to_ethemes("A b"), "x").unwrap().1, th);
        // A file with little in it takes the stock values, and the name falls back to the file's.
        let (n, t) = FlTheme::from_ethemes("[colors]\nselected = \"#112233\"\nfuture_key = 1\n", "file").unwrap();
        assert_eq!((n.as_str(), t.selected), ("file", Some(Color::rgb(0x112233))));
        assert_eq!(t.highlight, FlTheme::dark().highlight);
        // Mistakes name their key.
        assert!(FlTheme::from_ethemes("[colors]\nselected = \"red\"\n", "f").unwrap_err().contains("selected"));
        assert!(FlTheme::from_ethemes("[theme]\nskin = \"Pear\"\n", "f").unwrap_err().contains("skin"));
        assert!(FlTheme::from_ethemes("format = 99\n", "f").unwrap_err().contains("newer"));
        assert!(FlTheme::from_ethemes("not toml [", "f").is_err());
    }
}
