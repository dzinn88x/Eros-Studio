// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! The audio logger's menu and commands (TOOLS > Retro audio capture); the log itself is `crate::audio_log`.
// spec: ui/audio-logger.md

use crate::app::{App, State};
use crate::audio_log::{enabled, minutes, LENGTH, MINUTES, ON};
use crate::playlist::{Cmd, Mark, PItem};
use crate::record::RecCmd;

/// TOOLS > Retro audio capture > Settings ▸.
pub fn items(s: &State) -> Vec<PItem> {
    let now = minutes(&s.session.settings);
    let mut items = vec![PItem::head("Keep the last")];
    items.extend(MINUTES.iter().map(|&m| {
        PItem::new(format!("{m} minute{}", if m == 1 { "" } else { "s" }), Cmd::Rec(RecCmd::AudioLog(m))).mark(Mark::Radio(m == now))
    }));
    items
}

impl App {
    /// TOOLS > Retro audio capture > Enabled.
    pub fn toggle_audio_log(&mut self) {
        let on = !enabled(&self.state.session.settings);
        crate::settings_file::set_flag(ON, on);
        self.audio_log.tick(&self.state.session.settings);
        self.state.message = Some(if on { format!("Retro audio capture on: keeps the last {} minute(s) of what plays", minutes(&self.state.session.settings)) } else { "Retro audio capture off".into() });
    }

    pub fn set_audio_log_minutes(&mut self, m: u32) -> String {
        crate::settings_file::write(LENGTH, &m.to_string());
        format!("Retro audio capture: keeps the last {m} minute(s)")
    }

    /// TOOLS > Retro audio capture > Open capture in audio editor: the log (silence at either end left out) into a WAV in the
    /// `Recorded` folder, and into Tesla on the master track as One-click recording's takes go.
    pub fn dump_audio_log(&mut self) -> String {
        if !enabled(&self.state.session.settings) {
            return "Retro audio capture is off: TOOLS > Retro audio capture > Enabled".into();
        }
        let (l, r) = self.audio_log.audio();
        if l.is_empty() {
            return "The audio logger has heard nothing yet".into();
        }
        let bytes = wav_f32(self.audio_log.rate.max(1), &l, &r);
        let dir = crate::track_rec::folder(&self.state.session);
        let name = format!("Audio log_{}.wav", chrono::Local::now().format("%Y-%m-%d %H-%M-%S"));
        let path = dir.join(name);
        let wrote = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, bytes));
        match wrote {
            Ok(()) => self.take_to_editor(&path),
            Err(e) => format!("{} could not be written: {e}", path.display()),
        }
    }
}

/// A stereo 32-bit float WAV file.
fn wav_f32(rate: u32, l: &[f32], r: &[f32]) -> Vec<u8> {
    let n = l.len().min(r.len());
    let data = (n * 8) as u32;
    let mut b = Vec::with_capacity(44 + n * 8);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 8).to_le_bytes());
    b.extend_from_slice(&8u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for i in 0..n {
        b.extend_from_slice(&l[i].to_le_bytes());
        b.extend_from_slice(&r[i].to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    

}
