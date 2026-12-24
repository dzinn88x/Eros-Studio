// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88/Eros-Studio (a fork of Lemon Studio)

//! Channel menu ▸ Pin to Eros Sampler (C5): the channel's plug-in plays one C5 note alone, rendered as an export renders
//! (with its progress panel), the render becomes an `.eaudio` file in C5 (`os_session::pin`), and the channel turns
//! into an Eros Sampler channel that plays it: same name, colour, notes, mixer track, levels and pitch knob (one undo
//! step; the undo brings the plug-in back as it was).

use std::path::PathBuf;

use crate::app::{App, State};
use crate::control::command::Command;
use crate::dialog::{spans, Kind};
use os_session::pin;

/// A pin under way: the channel by id, its name to keep, and where the capture goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub channel: u32,
    pub name: String,
    pub dir: PathBuf,
    pub wav: PathBuf,
}

/// Where captured sounds go: the data folder's Captured folder (else the user folder, else the temporary one).
pub fn folder(s: &State) -> PathBuf {
    crate::data_folder_ui::folder(s).or_else(crate::user_dir::theme_dir).unwrap_or_else(std::env::temp_dir).join(pin::FOLDER)
}

/// The commands that make channel `id` (named `name`) an Eros Sampler channel playing `file`: the instrument is
/// replaced (notes, mixer track and levels stay), the file is loaded, and the name comes back.
fn commands(id: u32, name: &str, file: &std::path::Path) -> (Vec<Command>, impl FnOnce(&[serde_json::Value]) -> Vec<Command>) {
    let first = vec![Command::ReplaceInstrument { channel: id, plugin: None }];
    let (name, file) = (name.to_string(), file.to_string_lossy().into_owned());
    (first, move |r: &[serde_json::Value]| {
        let Some(new) = r.first().and_then(|v| v["channel"].as_u64()) else { return Vec::new() };
        let new = new as u32;
        vec![
            Command::LoadSample { channel: new, path: file },
            serde_json::from_value(serde_json::json!({ "op": "set_channel", "channel": new, "name": name })).expect("a set_channel command"),
        ]
    })
}

/// The capture `file` put into the channel `id` as `commands` says; the hint bar's message.
pub fn apply(s: &mut State, id: u32, name: &str, file: &std::path::Path) -> String {
    crate::control_ui::settle_ids(s);
    let (first, then) = commands(id, name, file);
    match crate::control_ui::command_then(s, pin::STEP, first, move |_, r| then(r)) {
        Ok(_) => format!("{name}: pinned to Eros Sampler ({})", file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
        Err(e) => format!("Pin failed: {e}"),
    }
}

impl App {
    /// Rack row `row`: render its C5 probe; `pin_done` takes the file.
    pub fn pin_to_sampler(&mut self, row: usize) {
        if self.state.session.export.is_some() {
            return;
        }
        crate::control_ui::settle_ids(&mut self.state);
        let s = &self.state;
        let Some(ch) = s.session.project.channels.get(row) else { return };
        if !pin::can_pin(ch) {
            return self.tell(Kind::Warning, pin::STEP, spans(&["Only a channel that plays a plug-in can be pinned."]));
        }
        let name = ch.name.clone().or_else(|| ch.plugin.clone()).unwrap_or_else(|| "Captured".into());
        let id = ch.id.0;
        let tempo = s.session.project.tick_tempo(s.tempo());
        let base = crate::rack::play_project(s);
        let (probe, number) = match pin::probe(&base, ch.index, tempo) {
            Ok(p) => p,
            Err(e) => return self.tell(Kind::Warning, pin::STEP, spans(&[&e])),
        };
        let dir = folder(s);
        let work = std::env::temp_dir().join(format!("eros-pin-{}", std::process::id()));
        if let Err(e) = std::fs::create_dir_all(&work) {
            self.state.message = Some(format!("Pin failed: {}: {e}", work.display()));
            return self.invalidate();
        }
        let mut job = crate::pattern_render_ui::job(s, &work, "probe");
        job.tempo = (tempo, f64::from(probe.pattern(number).and_then(|p| p.length).unwrap_or(0)) / f64::from(probe.ppq.max(1)));
        let wav = job.file(0);
        self.pin = Some(Pending { channel: id, name, dir, wav });
        self.start_export_mode(job, probe, os_engine::PlayMode::Pattern(number));
    }

    /// The probe is rendered (`App::export_tick`): the capture and the channel's change, or what went wrong.
    pub fn pin_done(&mut self, p: Pending, r: Result<(f64, Vec<PathBuf>), String>) {
        let msg = match r.and_then(|(_, files)| files.first().cloned().ok_or_else(|| "no file was written".to_string())) {
            Err(e) => format!("Pin failed: {e}"),
            Ok(wav) => {
                let made = pin::compile(&wav, &p.name, &p.dir);
                let _ = std::fs::remove_file(&wav);
                match made {
                    Ok(file) => apply(&mut self.state, p.channel, &p.name, &file),
                    Err(e) => format!("Pin failed: {e}"),
                }
            }
        };
        self.state.message = Some(msg);
        self.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project with a channel "My Lead" that plays a plug-in (none is built into this fork, so the instance is not
    /// hosted: the channel is what the project says), its index and mixer track.
    fn app_with_plugin_channel() -> (App, usize, u16, u16) {
        let mut app = App::new(None);
        app.state.session.project = crate::locked::Locked::new(crate::projects::test_project());
        let p = app.state.session.project.get_mut();
        let row = crate::projects::add_plugin_channel(p, "Lead.vst3");
        p.channels[row].name = Some("My Lead".into());
        let (index, track) = (p.channels[row].index, p.channels[row].mixer_track);
        p.patterns[0].notes.push(os_model::Note::step(index, 4));
        (app, row, index, track)
    }

    fn wait(app: &mut App) {
        let t0 = std::time::Instant::now();
        while app.state.session.export.is_some() {
            assert!(t0.elapsed().as_secs() < 90, "the render did not finish");
            app.export_tick();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The capture goes into the channel: a sampler channel with the file, its root C5, its name, notes and mixer
    /// track, and one undo step that brings the plug-in channel back.
    #[test]
    fn the_capture_replaces_the_instrument_and_undoes() {
        let (mut app, row, index, track) = app_with_plugin_channel();
        let dir = std::env::temp_dir().join(format!("eros-pin-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("r.wav");
        let tone: Vec<f32> = (0..22050).flat_map(|i| { let x = (i as f32 * 0.06).sin() * 0.5; [x, x] }).collect();
        os_engine::wav::write_f32_stereo(&mut std::fs::File::create(&wav).unwrap(), 44100, &tone).unwrap();
        let file = pin::compile(&wav, "My Lead", &dir.join(pin::FOLDER)).unwrap();
        crate::control_ui::settle_ids(&mut app.state);
        let id = app.state.session.project.channels[row].id.0;
        let msg = apply(&mut app.state, id, "My Lead", &file);
        assert!(msg.contains("pinned"), "{msg}");
        let ch = app.state.session.project.channels.iter().find(|c| c.index == index).expect("the channel stays");
        assert!(ch.kind.is_sampler());
        assert_eq!((ch.name.as_deref(), ch.mixer_track, ch.misc.root), (Some("My Lead"), track, 60));
        assert_eq!(ch.sample_path.as_deref().map(std::path::Path::new), Some(file.as_path()));
        assert!(app.state.session.project.patterns[0].notes.iter().any(|n| n.channel == index), "notes stay");
        crate::history_ui::undo(&mut app.state);
        let ch = app.state.session.project.channels.iter().find(|c| c.index == index).unwrap();
        assert_eq!((ch.kind, ch.plugin.as_deref(), ch.name.as_deref()), (os_model::ChannelKind::Plugin, Some("Lead.vst3"), Some("My Lead")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The probe renders through the export path and leaves the project alone; a plug-in that makes no sound (here
    /// none is hosted) is told, and the channel is not changed.
    #[test]
    fn a_silent_plugin_is_not_pinned() {
        let (mut app, row, index, _) = app_with_plugin_channel();
        let patterns = app.state.session.project.patterns.len();
        app.pin_to_sampler(row);
        assert!(app.pin.is_some() || app.state.message.is_some());
        wait(&mut app);
        assert!(app.pin.is_none());
        let msg = app.state.message.clone().unwrap_or_default();
        assert!(msg.starts_with("Pin failed") && msg.contains("no sound"), "{msg}");
        let ch = app.state.session.project.channels.iter().find(|c| c.index == index).unwrap();
        assert_eq!(ch.kind, os_model::ChannelKind::Plugin);
        assert_eq!(app.state.session.project.patterns.len(), patterns);
    }

    #[test]
    fn a_sampler_channel_is_refused() {
        let mut app = App::new(None);
        app.state.session.project = crate::locked::Locked::new(crate::projects::test_project());
        app.pin_to_sampler(0);
        assert!(app.pin.is_none() && app.state.session.export.is_none());
        assert_eq!(app.state.dialogs.len(), 1, "a warning box");
    }
}
