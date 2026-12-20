// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! The DAW's side of a plugin helper process.

use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use os_pluginipc::Gone;
use os_pluginipc::audio::{Audio, REPLY_WORDS, Shape};
use os_pluginipc::msg::{Msg, ParamChange, Wire, WireParam};

/// How long the helper may take to load a plugin.
const LOAD_TIMEOUT: Duration = Duration::from_secs(20);
/// How long the helper may take to hand over the plugin's state (the UI waits for it).
const STATE_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a plugin may take to build its editor (the UI waits, as it does for an editor in process).
const EDITOR_TIMEOUT: Duration = Duration::from_secs(15);
/// How long one block may take before the helper counts as hung. Generous: a stalled helper must not stall the DAW for
/// ever, but a slow offline render is not a hang.
const BLOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// What to start.
pub struct Spawn<'a> {
    /// The `eros-plugin-host` program.
    pub helper: &'a Path,
    /// The plugin file and, inside it, the plugin's id.
    pub path: &'a Path,
    pub id: &'a str,
    pub rate: u32,
    pub max_frames: u32,
}

/// A plugin running in a helper process.
pub struct Remote {
    child: Child,
    wire: Wire,
    audio: Audio,
    /// What the plugin said it needs.
    pub inputs: u32,
    pub outputs: u32,
    pub latency: u32,
    /// The plugin has an editor.
    pub editor: bool,
    dead: Option<Gone>,
    /// What the helper reported with the last block.
    pub reply: [u32; REPLY_WORDS],
    /// What the plugin can do (see `caps`).
    pub caps: u32,
    /// The plugin is activated and the helper serves audio (see [`Remote::activate`]).
    pub activated: bool,
}

impl Remote {
    pub fn spawn(s: Spawn) -> Result<Remote, String> {
        let shape = Shape { inputs: 2, outputs: 2, max_frames: s.max_frames };
        let (audio, shm_fd, bell) = Audio::host(shape).map_err(|e| e.to_string())?;
        let (mine, theirs) = Wire::pair().map_err(|e| e.to_string())?;
        let keep = [shm_fd.as_raw_fd(), bell.raw_fd(), theirs.raw_fd()];
        let mut cmd = Command::new(s.helper);
        cmd.arg(format!("--fds={},{},{}", keep[0], keep[1], keep[2])).arg(format!("--shape={},{},{}", shape.inputs, shape.outputs, shape.max_frames));
        cmd.stdin(Stdio::null());
        // The three descriptors the helper needs stay open across exec; everything else is close-on-exec already.
        unsafe {
            cmd.pre_exec(move || {
                for fd in keep {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        let child = cmd.spawn().map_err(|e| format!("cannot start the plugin helper: {e}"))?;
        drop((shm_fd, bell, theirs));
        let mut r = Remote { child, wire: mine, audio, inputs: 2, outputs: 2, latency: 0, editor: false, dead: None, reply: [0; REPLY_WORDS], caps: 0, activated: false };
        let load = Msg::Load { path: s.path.to_string_lossy().into_owned(), class: s.id.to_owned(), rate: s.rate };
        r.wire.send(&load).map_err(|e| format!("the plugin helper ended at start: {e:?}"))?;
        match r.wire.recv(Some(LOAD_TIMEOUT)) {
            Ok(Msg::Loaded { inputs, outputs, latency, editor, caps }) => {
                r.editor = editor;
                r.caps = caps;
                r.inputs = inputs;
                r.outputs = outputs;
                r.latency = latency;
                Ok(r)
            }
            Ok(Msg::Failed(why)) => Err(why),
            Ok(_) | Err(Gone::Garbled) => Err("the plugin helper answered wrongly".into()),
            Err(g) => Err(format!("the plugin helper did not load the plugin: {g:?} (it may have crashed in the plugin's own start)")),
        }
    }

    /// The helper's process id.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Why the plugin stopped, once it did (a crash, a hang, a helper that ended).
    pub fn gone(&self) -> Option<Gone> {
        self.dead
    }

    /// The signal that ended the helper, if it was one (SIGSEGV for a crash in the plugin).
    pub fn crash_signal(&mut self) -> Option<i32> {
        use std::os::unix::process::ExitStatusExt;
        self.child.try_wait().ok().flatten().and_then(|s| s.signal())
    }

    fn mark<T>(&mut self, r: Result<T, Gone>) -> Result<T, Gone> {
        if let Err(g) = &r {
            self.dead.get_or_insert(*g);
            if *g == Gone::Timeout {
                // A hung helper is killed: it must not keep its CPU or its audio device.
                let _ = self.child.kill();
            }
        }
        r
    }

    /// Runs one block with `events` (see `events::encode`); the outputs are silent once the plugin is gone.
    pub fn process(&mut self, inputs: &[&[f32]], events: &[u8], outputs: &mut [&mut [f32]]) -> Result<(), Gone> {
        if let Some(g) = self.dead {
            outputs.iter_mut().for_each(|o| o.fill(0.0));
            return Err(g);
        }
        let r = self.audio.process(inputs, events, outputs, BLOCK_TIMEOUT);
        match self.mark(r) {
            Ok(reply) => {
                self.reply = reply;
                Ok(())
            }
            Err(g) => Err(g),
        }
    }

    pub fn set_param(&mut self, id: u32, value: f64) -> Result<(), Gone> {
        let r = self.wire.send(&Msg::SetParam { id, value });
        self.mark(r)
    }

    pub fn save_state(&mut self) -> Result<Vec<u8>, Gone> {
        let r = self.wire.send(&Msg::GetState).and_then(|()| match self.wire.recv(Some(STATE_TIMEOUT))? {
            Msg::State(s) => Ok(s),
            _ => Err(Gone::Garbled),
        });
        self.mark(r)
    }

    fn ask(&mut self, m: &Msg) -> Result<Msg, Gone> {
        let r = self.wire.send(m).and_then(|()| self.wire.recv(Some(STATE_TIMEOUT)));
        self.mark(r)
    }

    /// The plugin's parameters.
    pub fn params(&mut self) -> Result<Vec<WireParam>, Gone> {
        match self.ask(&Msg::GetParams)? {
            Msg::Params(p) => Ok(p),
            _ => self.mark(Err(Gone::Garbled)),
        }
    }

    /// The normalized value of each of `ids` (NaN for one the plugin does not know).
    pub fn values(&mut self, ids: &[u32]) -> Result<Vec<f64>, Gone> {
        match self.ask(&Msg::GetValues(ids.to_vec()))? {
            Msg::Values(v) if v.len() == ids.len() => Ok(v),
            _ => self.mark(Err(Gone::Garbled)),
        }
    }

    /// The plugin's text for `value` of parameter `id`.
    pub fn text(&mut self, id: u32, value: f64) -> Result<Option<String>, Gone> {
        match self.ask(&Msg::GetText { id, value })? {
            Msg::Text(t) => Ok(t),
            _ => self.mark(Err(Gone::Garbled)),
        }
    }

    /// Hands the plugin `state` (if any), then activates it and starts the audio: a plugin reads its state before it is
    /// activated, so this is the order. Until it is done the helper serves no blocks.
    pub fn activate(&mut self, state: Option<&[u8]>) -> Result<(), String> {
        if self.activated {
            return Ok(());
        }
        if let Some(s) = state {
            self.load_state(s).map_err(|g| format!("the plugin helper ended while loading the state ({g:?})"))?;
        }
        self.wire.send(&Msg::Activate).map_err(|g| format!("the plugin helper ended ({g:?})"))?;
        match self.wire.recv(Some(LOAD_TIMEOUT)) {
            Ok(Msg::Loaded { latency, caps, .. }) => {
                self.latency = latency;
                self.caps = caps;
                self.activated = true;
                Ok(())
            }
            Ok(Msg::Failed(why)) => Err(why),
            Ok(_) | Err(Gone::Garbled) => Err("the plugin helper answered wrongly".into()),
            Err(g) => Err(format!("the plugin helper did not activate the plugin: {g:?}")),
        }
    }

    /// Opens the plugin's editor inside the host window `parent` (an X11 window id). Its size in pixels.
    pub fn open_editor(&mut self, parent: u64, scale: f32) -> Result<(u32, u32), String> {
        let sent = self.wire.send(&Msg::OpenEditor { parent, scale });
        let r = sent.and_then(|()| self.wire.recv(Some(EDITOR_TIMEOUT)));
        match self.mark(r) {
            Ok(Msg::EditorOpened(r)) => r,
            Ok(_) => Err("the plugin helper answered wrongly".into()),
            Err(g) => Err(format!("the plugin helper stopped while opening the editor ({g:?})")),
        }
    }

    pub fn close_editor(&mut self) {
        let r = self.wire.send(&Msg::Editor { open: false });
        let _ = self.mark(r);
    }

    /// One UI tick with the helper: the values of `ids`, what the plugin changed by itself, the editor's size.
    pub fn poll(&mut self, ids: &[u32]) -> Result<(Vec<f64>, Vec<ParamChange>, Option<(u32, u32)>), Gone> {
        match self.ask(&Msg::Poll(ids.to_vec()))? {
            Msg::Polled { values, events, size } if values.len() == ids.len() => Ok((values, events, size)),
            _ => self.mark(Err(Gone::Garbled)),
        }
    }

    pub fn load_state(&mut self, state: &[u8]) -> Result<(), Gone> {
        let r = self.wire.send(&Msg::SetState(state.to_vec()));
        self.mark(r)
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.wire.send(&Msg::Bye);
        // Give it a moment to leave on its own, then make sure it is gone.
        for _ in 0..20 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
