// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! The AUTO window of the mixer (Eros Studio's design, EROS_AUTOMX): Auto-Mix and Auto-Master, made by the analysis in
//! `os_session::automix` (no neural model). This is the window's state and its steps: the measuring runs on a thread of
//! its own, polled from the interface's tick; the result is written as one undo step, and each track keeps an intensity
//! between what it had and what the plan gave it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use os_session::automix::{self, Features, Measured, Profile, Row};

/// Which of the two runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mix,
    Master,
}

/// What the window's controls do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AutoAct {
    Run(Kind),
    Profile(Profile),
    /// The mode: true measures a reference song, false uses the profile alone.
    Reference(bool),
    LoadReference,
    /// Compare before / after (A/B): bypass the plan and back.
    Bypass,
    Revert,
    /// Row `.0`'s intensity, in tenths (0..=10).
    Intensity(usize, u8),
}

/// A measuring in progress.
struct Job {
    kind: Kind,
    profile: Profile,
    done: Arc<AtomicUsize>,
    total: usize,
    rx: mpsc::Receiver<(Vec<Measured>, Option<Features>)>,
}

#[derive(Default)]
pub struct AutoUi {
    pub pos: (f32, f32),
    pub placed: bool,
    pub profile: Profile,
    /// The mode: a reference song is measured too.
    pub with_reference: bool,
    pub reference: Option<(PathBuf, Features)>,
    job: Option<Job>,
    /// What the runs changed, mix rows first.
    pub rows: Vec<Row>,
    pub bypass: bool,
    /// What the window says under the buttons.
    pub status: String,
}

impl AutoUi {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// How far the measuring is (0..=1), when one runs.
    pub fn progress(&self) -> Option<f32> {
        let j = self.job.as_ref()?;
        Some((j.done.load(Ordering::Relaxed) as f32 / j.total.max(1) as f32).min(1.0))
    }

    pub fn applied(&self) -> bool {
        !self.rows.is_empty()
    }
}

/// The mixer's AUTO button: the window in front, centred the first time.
pub fn open(s: &mut crate::app::State) {
    use crate::app::Win;
    if !s.shown(Win::Auto) && !s.auto.placed {
        let (w, h) = crate::views::auto::SIZE;
        s.auto.pos = (((s.screen.0 - w) / 2.0).max(0.0).round(), ((s.screen.1 - h) / 2.0).max(crate::views::work_y(s)).round());
        s.auto.placed = true;
    }
    s.raise(Win::Auto);
}

impl crate::app::App {

    pub fn auto_act(&mut self, a: AutoAct) {
        match a {
            AutoAct::Run(kind) => self.auto_run(kind),
            AutoAct::Profile(p) => self.state.auto.profile = p,
            AutoAct::Reference(on) => self.state.auto.with_reference = on,
            AutoAct::LoadReference => self.auto_reference_dialog(),
            AutoAct::Bypass => {
                if self.state.auto.applied() {
                    self.state.auto.bypass = !self.state.auto.bypass;
                    self.auto_write("Auto compare");
                }
            }
            AutoAct::Revert => {
                if self.state.auto.applied() {
                    self.state.auto.bypass = true;
                    self.auto_write("Revert AUTO");
                    self.state.auto.rows.clear();
                    self.state.auto.bypass = false;
                    self.state.auto.status = "AUTO cleared: the values from before are back.".into();
                }
            }
            AutoAct::Intensity(row, tenths) => {
                if let Some(r) = self.state.auto.rows.get_mut(row) {
                    r.intensity = f64::from(tenths.min(10)) / 10.0;
                    self.state.auto.bypass = false;
                    self.auto_write("Auto intensity");
                }
            }
        }
        self.invalidate();
    }

    /// Writes the rows as they stand (one undo step), saying so when it fails.
    fn auto_write(&mut self, step: &str) {
        let s = &mut self.state;
        if let Err(e) = automix::apply(&mut s.session, &s.auto.rows, s.auto.bypass, step) {
            s.auto.status = e;
        }
        s.session.dirty = true;
    }

    fn auto_reference_dialog(&mut self) {
        let dlg = crate::filedlg::FileDlg::new(crate::filedlg::Mode::Open, "Load a reference song", "auto-reference", crate::dialog::Then::AutoReference)
            .filter("Audio", &["wav", "mp3", "flac", "ogg", "eaudio"]);
        self.file_dialog(dlg);
    }

    /// The reference song picked: measured now (a few seconds at most), kept for the runs.
    pub fn auto_reference_chosen(&mut self, path: PathBuf) {
        match automix::measure_file(&path) {
            Some(f) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.state.auto.status = format!("Reference: {name} ({:.1} dB RMS)", f.rms_db);
                self.state.auto.reference = Some((path, f));
                self.state.auto.with_reference = true;
            }
            None => self.state.auto.status = "That file is silent or could not be read.".into(),
        }
        self.invalidate();
    }

    fn auto_run(&mut self, kind: Kind) {
        let s = &mut self.state;
        if s.auto.busy() {
            return;
        }
        let sources = automix::sources(&s.session);
        let total: usize = sources.iter().map(|(_, f)| f.len()).sum();
        if total == 0 {
            s.auto.status = "No samples play on the mixer tracks: there is nothing to measure.".into();
            return;
        }
        if s.auto.with_reference && s.auto.reference.is_none() {
            s.auto.status = "Load a reference song first, or switch to the direct mode.".into();
            return;
        }
        let done = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let counter = done.clone();
        let reference = s.auto.with_reference.then(|| s.auto.reference.as_ref().map(|r| r.1)).flatten();
        std::thread::spawn(move || {
            let measured = automix::measure(&sources, || {
                counter.fetch_add(1, Ordering::Relaxed);
            });
            let _ = tx.send((measured, reference));
        });
        s.auto.status = match kind {
            Kind::Mix => "Measuring the tracks for Auto-Mix...".into(),
            Kind::Master => "Measuring the tracks for Auto-Master...".into(),
        };
        s.auto.job = Some(Job { kind, profile: s.auto.profile, done, total, rx });
    }

    /// The interface tick: a finished measuring becomes a plan, written as one undo step.
    pub fn auto_tick(&mut self) {
        let Some(job) = &self.state.auto.job else { return };
        let got = match job.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => {
                if self.state.shown(crate::app::Win::Auto) {
                    self.invalidate();
                }
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        let (kind, profile) = (job.kind, job.profile);
        self.state.auto.job = None;
        match got {
            Some((measured, reference)) if !measured.is_empty() => self.auto_finish(kind, profile, &measured, reference.as_ref()),
            _ => self.state.auto.status = "No sound found in the samples: nothing changed.".into(),
        }
        self.invalidate();
    }

    fn auto_finish(&mut self, kind: Kind, profile: Profile, measured: &[Measured], reference: Option<&Features>) {
        let s = &mut self.state;
        // A run again starts from the values before the earlier run of its kind.
        let master = kind == Kind::Master;
        let old: Vec<Row> = s.auto.rows.iter().filter(|r| r.master == master).cloned().collect();
        if !old.is_empty() {
            let _ = automix::apply(&mut s.session, &old, true, "Revert AUTO");
            s.auto.rows.retain(|r| r.master != master);
        }
        let rows = match kind {
            Kind::Mix => {
                let plan = automix::mix_plan(measured, profile, reference);
                automix::rows(&s.session, &plan, false)
            }
            Kind::Master => {
                // The master is planned from the tracks as they play now.
                let now: Vec<(u16, automix::Setting)> = measured
                    .iter()
                    .filter_map(|m| {
                        let t = s.session.project.mixer.iter().find(|t| t.index == m.track)?;
                        Some((m.track, automix::Setting { volume: t.volume.unwrap_or(0.8), pan: 0.0, stereo: 0.0 }))
                    })
                    .collect();
                let plan = automix::master_plan(measured, &now, profile, reference);
                automix::rows(&s.session, &[(0, plan)], true)
            }
        };
        let n = rows.len();
        s.auto.rows.extend(rows);
        s.auto.rows.sort_by_key(|r| (r.master, r.track));
        s.auto.bypass = false;
        let step = if master { "Auto-Master" } else { "Auto-Mix" };
        let fresh: Vec<Row> = s.auto.rows.iter().filter(|r| r.master == master).cloned().collect();
        s.auto.status = match automix::apply(&mut s.session, &fresh, false, step) {
            Ok(()) => format!("{step} done: {n} track(s), profile {}.", profile.label()),
            Err(e) => e,
        };
        s.session.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(path: &std::path::Path, hz: f32, amp: f32) {
        let data: Vec<u8> = (0..44100u32)
            .flat_map(|i| ((amp * 32767.0 * (i as f32 * hz * std::f32::consts::TAU / 44100.0).sin()) as i16).to_le_bytes())
            .collect();
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + data.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend([1, 0, 1, 0]);
        b.extend(44100u32.to_le_bytes());
        b.extend(88200u32.to_le_bytes());
        b.extend([2, 0, 16, 0]);
        b.extend(b"data");
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        std::fs::write(path, b).unwrap();
    }

    fn wait(app: &mut crate::app::App) {
        for _ in 0..400 {
            app.auto_tick();
            if !app.state.auto.busy() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the measuring did not finish");
    }

    #[test]
    #[allow(deprecated)]
    fn auto_mix_and_master_run_and_revert() {
        let dir = std::env::temp_dir().join(format!("eros-automix-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("bass.wav"), dir.join("hat.wav"));
        wav(&a, 60.0, 0.9);
        wav(&b, 7000.0, 0.05);
        let mut app = crate::app::App::new(None);
        app.state.session.control.settle(app.state.session.project.get_mut());
        for (name, f) in [("Bass", &a), ("Hat", &b)] {
            let cmd = serde_json::json!({"op": "add_channel", "name": name, "sample": f.to_string_lossy()});
            os_session::control::apply_in(&mut app.state.session, &os_session::control::By::User, None, vec![serde_json::from_value(cmd).unwrap()]).unwrap();
        }
        let vol = |app: &crate::app::App, n: u16| app.state.session.project.mixer.iter().find(|m| m.index == n).map(|m| (m.volume, m.pan)).unwrap();
        let tracks: Vec<u16> = app.state.session.project.channels.iter().filter(|c| c.sample_path.is_some()).map(|c| c.mixer_track).collect();
        assert_eq!(tracks.len(), 2);
        let before: Vec<_> = tracks.iter().map(|&t| vol(&app, t)).collect();

        app.auto_act(AutoAct::Run(Kind::Mix));
        wait(&mut app);
        assert_eq!(app.state.auto.rows.len(), 2, "{}", app.state.auto.status);
        let after: Vec<_> = tracks.iter().map(|&t| vol(&app, t)).collect();
        assert_ne!(before, after, "the faders moved");
        // Intensity 0 gives the values before; bypass and back; a revert clears.
        app.auto_act(AutoAct::Intensity(0, 0));
        assert_eq!(vol(&app, app.state.auto.rows[0].track).0.unwrap_or(0.8), app.state.auto.rows[0].before.volume);
        app.auto_act(AutoAct::Intensity(0, 10));
        app.auto_act(AutoAct::Bypass);
        assert_eq!(tracks.iter().map(|&t| vol(&app, t)).collect::<Vec<_>>().len(), 2);
        assert_eq!(vol(&app, app.state.auto.rows[1].track).0.unwrap_or(0.8), app.state.auto.rows[1].before.volume, "bypass");
        app.auto_act(AutoAct::Bypass);
        app.auto_act(AutoAct::Run(Kind::Master));
        wait(&mut app);
        assert!(app.state.auto.rows.iter().any(|r| r.master), "{}", app.state.auto.status);
        app.auto_act(AutoAct::Revert);
        assert!(app.state.auto.rows.is_empty());
        let reverted: Vec<_> = tracks.iter().map(|&t| vol(&app, t)).collect();
        assert_eq!(reverted.iter().map(|v| v.0.unwrap_or(0.8)).collect::<Vec<_>>(), before.iter().map(|v| v.0.unwrap_or(0.8)).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_to_measure_says_so() {
        let mut app = crate::app::App::new(None);
        app.auto_act(AutoAct::Run(Kind::Mix));
        assert!(!app.state.auto.busy());
        assert!(app.state.auto.status.contains("nothing to measure"));
        app.auto_act(AutoAct::Reference(true));
        assert!(app.state.auto.with_reference);
    }
}
