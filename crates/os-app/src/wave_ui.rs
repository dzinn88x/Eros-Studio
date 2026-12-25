// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Eros Wave, the audio and spectral editor: a floating window on one channel's sample (Edit sample... in the
//! Playlist's channel menu). It shows the wave, the spectrogram or both, takes a selection (time, and with the
//! spectrogram also frequency), edits (`os_dsp::wave`), plays what is selected, and puts the result into the channel
//! (a new WAV, one undo step) or into a new audio clip channel. Eros Studio's design: the original's Tesla is gone.

use std::path::PathBuf;

use os_dsp::wave::{self, Buf};

use crate::app::{App, State, Win};
use crate::control::command::Command;

/// Edits kept for Undo (each is the whole sound before the edit).
pub const MAX_UNDO: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    Wave,
    Spec,
    #[default]
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Trim,
    Cut,
    Silence,
    Reverse,
    Invert,
    Normalize,
    FadeIn,
    FadeOut,
    Declick,
    Erase,
}

impl Op {
    pub const ALL: [Op; 10] = [Op::Trim, Op::Cut, Op::Silence, Op::Reverse, Op::Invert, Op::Normalize, Op::FadeIn, Op::FadeOut, Op::Declick, Op::Erase];

    pub fn label(self) -> &'static str {
        match self {
            Op::Trim => "Trim",
            Op::Cut => "Cut",
            Op::Silence => "Silence",
            Op::Reverse => "Reverse",
            Op::Invert => "Invert",
            Op::Normalize => "Normalize",
            Op::FadeIn => "Fade in",
            Op::FadeOut => "Fade out",
            Op::Declick => "De-click",
            Op::Erase => "Erase",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Op::Trim => "Keep only the selection",
            Op::Cut => "Remove the selection; what follows moves up",
            Op::Silence => "Silence the selection",
            Op::Reverse => "Reverse the selection",
            Op::Invert => "Invert the phase of the selection",
            Op::Normalize => "Raise the selection (or all) to 0 dBFS at its peak",
            Op::FadeIn => "Fade in over the selection",
            Op::FadeOut => "Fade out over the selection",
            Op::Declick => "Mend clicks in the selection (or all)",
            Op::Erase => "Remove what is inside the selected time and frequency rectangle (draw one on the spectrogram)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WaveAct {
    View(Mode),
    Op(Op),
    /// A press in the wave or the spectrogram: a selection starts.
    Plot,
    /// A press on the mini-map: the view centres there.
    Mini,
    Undo,
    Redo,
    Play,
    Apply,
    NewChannel,
}

/// A selection: frames `a..b` and, from the spectrogram, a frequency range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sel {
    pub a: usize,
    pub b: usize,
    pub hz: Option<(f32, f32)>,
}

/// The spectrogram as last made: for which view and sound, as pixels.
pub struct Cache {
    pub key: (usize, usize, u64, usize, usize),
    pub px: Vec<u32>,
    pub w: usize,
    pub h: usize,
}

#[derive(Default)]
pub struct WaveUi {
    pub pos: (f32, f32),
    pub placed: bool,
    /// The channel being edited, by id, and its name.
    pub channel: Option<u32>,
    pub name: String,
    pub buf: Option<Buf>,
    pub undo: Vec<Buf>,
    pub redo: Vec<Buf>,
    pub mode: Mode,
    pub sel: Option<Sel>,
    /// The frames shown.
    pub view: (usize, usize),
    pub spec: Option<Cache>,
    /// Counts the edits, to know when the spectrogram is old.
    pub version: u64,
    pub status: String,
    pub dirty: bool,
}

impl WaveUi {
    pub fn frames(&self) -> usize {
        self.buf.as_ref().map_or(0, Buf::frames)
    }

    pub fn rate(&self) -> u32 {
        self.buf.as_ref().map_or(44100, |b| b.rate)
    }

    /// The selection, else the whole sound.
    pub fn span(&self) -> (usize, usize) {
        self.sel.filter(|s| s.b > s.a).map_or((0, self.frames()), |s| (s.a, s.b))
    }

    /// Runs `op` on the buffer: `Ok` with what the status says, `Err` when it cannot be done now. The sound before goes
    /// to the undo list.
    pub fn apply_op(&mut self, op: Op) -> Result<String, String> {
        let Some(buf) = self.buf.as_ref() else { return Err("No sound is open.".into()) };
        let sel = self.sel.filter(|s| s.b > s.a);
        let (a, b) = self.span();
        let needs = matches!(op, Op::Trim | Op::Cut | Op::Silence | Op::FadeIn | Op::FadeOut | Op::Erase);
        if needs && sel.is_none() {
            return Err(format!("{}: select something first.", op.label()));
        }
        if op == Op::Erase && sel.and_then(|s| s.hz).is_none() {
            return Err("Erase: draw a rectangle on the spectrogram (time and frequency).".into());
        }
        let mut next = buf.clone();
        let said = match op {
            Op::Trim => {
                next.trim(a, b);
                self.view = (0, next.frames());
                format!("Trimmed to {:.2} s", next.frames() as f64 / f64::from(next.rate))
            }
            Op::Cut => {
                next.cut(a, b);
                self.view = (0, next.frames());
                format!("Cut {:.2} s", (b - a) as f64 / f64::from(next.rate))
            }
            Op::Silence => {
                next.silence(a, b);
                "Silenced".into()
            }
            Op::Reverse => {
                next.reverse(a, b);
                "Reversed".into()
            }
            Op::Invert => {
                next.invert(a, b);
                "Phase inverted".into()
            }
            Op::Normalize => {
                if !next.normalize(a, b, 0.0) {
                    return Err("Normalize: it is silent.".into());
                }
                "Normalized to 0 dBFS".into()
            }
            Op::FadeIn => {
                next.fade_in(a, b, 0.0);
                "Faded in".into()
            }
            Op::FadeOut => {
                next.fade_out(a, b, 0.0);
                "Faded out".into()
            }
            Op::Declick => {
                let n = next.declick(a, b);
                if n == 0 {
                    return Err("De-click: no clicks found.".into());
                }
                format!("Mended {n} click(s)")
            }
            Op::Erase => {
                let (f0, f1) = sel.and_then(|s| s.hz).unwrap_or((0.0, 0.0));
                wave::erase(&mut next, a, b, f0, f1, 1.0, 0.15);
                format!("Erased {:.0}-{:.0} Hz", f0, f1)
            }
        };
        if matches!(op, Op::Trim | Op::Cut) {
            self.sel = None;
        }
        self.undo.push(std::mem::replace(self.buf.as_mut().expect("a sound"), next));
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
        self.version += 1;
        Ok(said)
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else { return false };
        let old = self.frames();
        if let Some(now) = self.buf.replace(prev) {
            self.redo.push(now);
        }
        self.after_history(old);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        let old = self.frames();
        if let Some(now) = self.buf.replace(next) {
            self.undo.push(now);
        }
        self.after_history(old);
        true
    }

    fn after_history(&mut self, old: usize) {
        self.dirty = true;
        self.version += 1;
        let n = self.frames();
        if n != old {
            self.view = (0, n);
        }
        self.view = (self.view.0.min(n), if self.view.1 == 0 { n } else { self.view.1.min(n) });
        if self.view.1 <= self.view.0 {
            self.view = (0, n);
        }
        self.sel = self.sel.filter(|s| s.b <= n);
    }

    /// Zooms the view by `factor` (below 1 in) around frame `at`.
    pub fn zoom(&mut self, at: usize, factor: f32) {
        let n = self.frames();
        let (a, b) = self.view;
        let len = ((b - a) as f32 * factor).clamp(256.0_f32.min(n as f32), n as f32).max(1.0) as usize;
        let frac = if b > a { (at.saturating_sub(a)) as f32 / (b - a) as f32 } else { 0.5 };
        let start = (at as f32 - frac * len as f32).max(0.0) as usize;
        let start = start.min(n.saturating_sub(len));
        self.view = (start, start + len);
        self.version += 0;
    }

    /// The spectrogram of the view at `w` x `h`, made when the view, the sound or the size is not what it was.
    pub fn refresh(&mut self, w: usize, h: usize) {
        let Some(buf) = self.buf.as_ref() else { return };
        if w == 0 || h == 0 {
            return;
        }
        let key = (self.view.0, self.view.1, self.version, w, h);
        if self.spec.as_ref().is_some_and(|c| c.key == key) {
            return;
        }
        let s = wave::spectrogram(buf, self.view.0, self.view.1, w, h);
        let px = s.data.iter().map(|&v| wave::obsidian(v)).collect();
        self.spec = Some(Cache { key, px, w, h });
    }
}

/// A file name that is free in `dir`: `<stem> (edited).wav`, then ` (edited 2)`...
fn free_wav(dir: &std::path::Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem} (edited).wav"));
    if !first.exists() {
        return first;
    }
    (2..).map(|k| dir.join(format!("{stem} (edited {k}).wav"))).find(|p| !p.exists()).unwrap_or(first)
}

/// Where the edited sounds go: the data folder's Edited folder (else the user folder, else the temporary one).
pub fn folder(s: &State) -> PathBuf {
    crate::data_folder_ui::folder(s).or_else(crate::user_dir::theme_dir).unwrap_or_else(std::env::temp_dir).join("Edited")
}

fn write_wav(buf: &Buf, path: &std::path::Path) -> Result<(), String> {
    let inter: Vec<f32> = buf.left.iter().zip(&buf.right).flat_map(|(l, r)| [*l, *r]).collect();
    let mut f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    os_engine::wav::write_f32_stereo(&mut f, buf.rate, &inter).map_err(|e| format!("{}: {e}", path.display()))
}

impl App {
    /// Edit sample...: rack row `row`'s sample opens in Eros Wave.
    pub fn wave_open(&mut self, row: usize) -> Option<String> {
        crate::control_ui::settle_ids(&mut self.state);
        let ch = self.state.session.project.channels.get(row)?;
        let path = ch.sample_path.clone().filter(|p| !p.is_empty())?;
        let (id, name) = (ch.id.0, ch.name.clone().unwrap_or_else(|| "Sample".into()));
        let file = std::path::PathBuf::from(crate::plugins::resolve_sample(&self.state.session.settings, &path));
        let sample = match os_engine::sample::load(&file) {
            Ok(s) => s,
            Err(e) => return Some(format!("Eros Wave: {}: {e}", file.display())),
        };
        let s = &mut self.state;
        let w = &mut s.wave;
        w.channel = Some(id);
        w.name = file.file_stem().map_or(name, |n| n.to_string_lossy().into_owned());
        let buf = Buf { rate: sample.rate, left: sample.left, right: sample.right };
        w.view = (0, buf.frames());
        w.buf = Some(buf);
        w.undo.clear();
        w.redo.clear();
        w.sel = None;
        w.spec = None;
        w.dirty = false;
        w.version += 1;
        w.status = format!("{} - {:.2} s at {} Hz", w.name, w.frames() as f64 / f64::from(w.rate()), w.rate());
        if !s.shown(Win::Wave) && !s.wave.placed {
            let (ww, hh) = crate::views::wave::SIZE;
            s.wave.pos = (((s.screen.0 - ww) / 2.0).max(0.0).round(), ((s.screen.1 - hh) / 2.0).max(crate::views::work_y(s)).round());
            s.wave.placed = true;
        }
        s.raise(Win::Wave);
        self.wave_refresh();
        self.invalidate();
        Some(format!("{} is in Eros Wave", self.state.wave.name))
    }

    /// The spectrogram for what the window shows now.
    pub fn wave_refresh(&mut self) {
        let (w, h) = crate::views::wave::spec_size(&self.state);
        if self.state.wave.mode != Mode::Wave {
            self.state.wave.refresh(w, h);
        }
    }

    pub fn wave_act(&mut self, a: WaveAct) {
        match a {
            WaveAct::View(m) => self.state.wave.mode = m,
            WaveAct::Op(op) => {
                self.state.wave.status = match self.state.wave.apply_op(op) {
                    Ok(m) | Err(m) => m,
                };
            }
            WaveAct::Plot => return self.wave_press(),
            WaveAct::Mini => {
                let at = crate::views::wave::mini_frame(&self.state, self.mouse.0);
                let w = &mut self.state.wave;
                let len = w.view.1 - w.view.0;
                let start = at.saturating_sub(len / 2).min(w.frames().saturating_sub(len));
                w.view = (start, start + len);
            }
            WaveAct::Undo => {
                let m = if self.state.wave.undo() { "Undone" } else { "Nothing to undo" };
                self.state.wave.status = m.into();
            }
            WaveAct::Redo => {
                let m = if self.state.wave.redo() { "Redone" } else { "Nothing to redo" };
                self.state.wave.status = m.into();
            }
            WaveAct::Play => self.wave_play(),
            WaveAct::Apply => self.wave_apply(false),
            WaveAct::NewChannel => self.wave_apply(true),
        }
        self.wave_refresh();
        self.damage_win(Win::Wave);
    }

    /// A press on the plot: the selection's anchor, and the drag that follows it.
    fn wave_press(&mut self) {
        let (x, y) = self.mouse;
        let s = &mut self.state;
        let f = crate::views::wave::frame_at(s, x);
        let hz = crate::views::wave::hz_at(s, y);
        s.wave.sel = Some(Sel { a: f, b: f, hz: hz.map(|h| (h, h)) });
        self.drag = Some(crate::app::Drag::Wave { a: f, hz });
        self.damage_win(Win::Wave);
    }

    /// The drag goes on: the selection from the anchor to the mouse.
    pub fn wave_drag(&mut self, a: usize, hz0: Option<f32>, x: f32, y: f32) {
        let s = &mut self.state;
        let f = crate::views::wave::frame_at(s, x);
        let hz = hz0.zip(crate::views::wave::hz_at_clamped(s, y));
        s.wave.sel = Some(Sel { a: a.min(f), b: a.max(f), hz: hz.map(|(p, q)| (p.min(q), p.max(q))) });
        self.damage_win(Win::Wave);
    }

    /// The drag ends: a click without a drag selects nothing.
    pub fn wave_release(&mut self) {
        let s = &mut self.state.wave;
        if s.sel.is_some_and(|x| x.b.saturating_sub(x.a) < 2) {
            s.sel = None;
        }
        if let Some(x) = s.sel {
            s.status = format!("Selected {:.3} s", (x.b - x.a) as f64 / f64::from(s.rate()));
        }
        self.damage_win(Win::Wave);
    }

    /// The wheel over the plot zooms in time around the mouse.
    pub fn wave_wheel(&mut self, d: f32) {
        let at = crate::views::wave::frame_at(&self.state, self.mouse.0);
        self.state.wave.zoom(at, if d > 0.0 { 0.7 } else { 1.0 / 0.7 });
        self.wave_refresh();
        self.damage_win(Win::Wave);
    }

    /// Plays the selection (else all) through the Browser's preview.
    fn wave_play(&mut self) {
        let Some(buf) = self.state.wave.buf.clone() else { return };
        if self.state.browser_play.take().is_some() {
            self.state.session.transport.stop_preview();
        }
        let (a, b) = self.state.wave.span();
        let mut part = buf;
        part.trim(a, b);
        let path = std::env::temp_dir().join(format!("eros-wave-preview-{}.wav", std::process::id()));
        match write_wav(&part, &path) {
            Ok(()) => self.preview_sample(&path.to_string_lossy()),
            Err(e) => self.state.wave.status = e,
        }
    }

    /// Writes the sound to a new WAV in the Edited folder and puts it into the channel (one undo step), or, with
    /// `new_channel`, into a new audio clip channel.
    fn wave_apply(&mut self, new_channel: bool) {
        let Some(buf) = self.state.wave.buf.clone() else { return };
        if buf.frames() == 0 {
            self.state.wave.status = "Nothing to apply: the sound is empty.".into();
            return;
        }
        let dir = folder(&self.state);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.state.wave.status = format!("{}: {e}", dir.display());
            return;
        }
        let stem = self.state.wave.name.clone();
        let file = free_wav(&dir, &stem);
        if let Err(e) = write_wav(&buf, &file) {
            self.state.wave.status = e;
            return;
        }
        let path = file.to_string_lossy().into_owned();
        crate::control_ui::settle_ids(&mut self.state);
        let cmd = if new_channel {
            let index = self.state.session.project.channels.iter().map(|c| c.index + 1).max().unwrap_or(0);
            let color = Some(self.state.session.clip_colors.new_channel(index));
            Command::AddChannel {
                name: Some(format!("{stem} (edited)")),
                plugin: None,
                sample: Some(path.clone()),
                track: None,
                kind: Some("audio_clip".into()),
                color: crate::control::command::color_text(color),
                target: None,
                points: Vec::new(),
                children: Vec::new(),
                state: None,
            }
        } else {
            let Some(id) = self.state.wave.channel else { return };
            Command::LoadSample { channel: id, path: path.clone() }
        };
        let name = if new_channel { "Eros Wave: new channel" } else { "Eros Wave edit" };
        self.state.wave.status = match crate::control_ui::command(&mut self.state, name, None, vec![cmd]) {
            Ok(_) => {
                self.state.wave.dirty = false;
                format!("Saved {}", file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
            }
            Err(e) => e,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui() -> WaveUi {
        let t: Vec<f32> = (0..44100).map(|i| (i as f32 * 0.06).sin() * 0.4).collect();
        WaveUi { buf: Some(Buf { rate: 44100, left: t.clone(), right: t }), view: (0, 44100), ..Default::default() }
    }

    #[test]
    fn edits_undo_and_redo() {
        let mut w = ui();
        assert!(w.apply_op(Op::Cut).is_err(), "needs a selection");
        w.sel = Some(Sel { a: 1000, b: 11000, hz: None });
        assert!(w.apply_op(Op::Cut).unwrap().starts_with("Cut"));
        assert_eq!(w.frames(), 34100);
        assert!(w.sel.is_none(), "a cut leaves no selection");
        w.sel = Some(Sel { a: 0, b: 10000, hz: None });
        assert!(w.apply_op(Op::Trim).is_ok());
        assert_eq!(w.frames(), 10000);
        assert!(w.apply_op(Op::Normalize).is_ok());
        assert!((w.buf.as_ref().unwrap().peak(0, 10000) - 1.0).abs() < 1e-5);
        assert!(w.undo() && w.undo());
        assert_eq!(w.frames(), 34100);
        assert!(w.redo());
        assert_eq!(w.frames(), 10000);
        assert!(w.undo() && w.undo() && !w.undo());
        assert_eq!(w.frames(), 44100);
        assert!(w.view.1 == 44100);
        // A new edit clears what could be redone.
        w.sel = Some(Sel { a: 0, b: 100, hz: None });
        w.apply_op(Op::Silence).unwrap();
        assert!(w.redo.is_empty());
    }

    #[test]
    fn erase_needs_a_rectangle_and_removes_the_band() {
        let mut w = ui();
        w.sel = Some(Sel { a: 4000, b: 30000, hz: None });
        assert!(w.apply_op(Op::Erase).unwrap_err().contains("rectangle"));
        // The tone is at 0.06 rad/sample = 421 Hz.
        w.sel = Some(Sel { a: 4000, b: 30000, hz: Some((300.0, 600.0)) });
        w.apply_op(Op::Erase).unwrap();
        let b = w.buf.as_ref().unwrap();
        assert!(b.peak(12000, 22000) < 0.05, "the tone is gone inside");
        assert!(b.peak(0, 2000) > 0.3, "and kept outside");
    }

    #[test]
    fn the_spectrogram_follows_the_view_and_the_edits() {
        let mut w = ui();
        w.refresh(120, 60);
        let first = w.spec.as_ref().unwrap().key;
        w.refresh(120, 60);
        assert_eq!(w.spec.as_ref().unwrap().key, first, "made once");
        w.zoom(22050, 0.5);
        assert_eq!(w.view.1 - w.view.0, 22050);
        w.refresh(120, 60);
        assert_ne!(w.spec.as_ref().unwrap().key, first);
        let c = w.spec.as_ref().unwrap();
        assert_eq!(c.px.len(), 120 * 60);
        // Zooming out past the whole sound stays at the whole sound.
        w.zoom(100, 100.0);
        assert_eq!(w.view, (0, 44100));
    }
}
