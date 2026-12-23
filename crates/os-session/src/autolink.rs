// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

#![allow(deprecated)] // writes the project directly (`crate::locked`; control-plane step 14 removes this)

//! Auto-link (Eros Studio's design, EROS_AUTOLINK): what is new gets a mixer track of its own.
//!
//! - A channel added to the rack takes a mixer track nobody uses, or a new one, and the track takes the channel's name
//!   and colour (`link_channel`).
//! - An audio clip dropped on a playlist track that plays through no mixer track gets one the same way, named after the
//!   playlist track (or after the file while the track still has its default name), and the playlist track is linked to it
//!   (`link_audio_track`): the next clips dropped on that track play through the same mixer track.
//! - Renaming the playlist track renames the mixer track it is linked to, while that one still carries the track's old
//!   name or none (`track_renamed`): a name the owner gave the mixer track is left alone.
//!
//! A mixer track is *free* when nothing has touched it: no name, colour, effect, send or changed level, no channel
//! plays through it, no other track sends to it and no audio track is linked to it.

use os_model::{MixerTrack, TrackLink};

use crate::edit::mixer::{add_track_in, inserts, track, track_mut};
use crate::session::Session;

fn untouched(t: &MixerTrack) -> bool {
    let fresh = MixerTrack::new(t.index);
    t.name.is_none()
        && t.color.is_none()
        && t.slots.iter().all(Option::is_none)
        && t.routes == fresh.routes
        && t.send_levels.is_empty()
        && (t.volume, t.pan, t.stereo_separation) == (fresh.volume, fresh.pan, fresh.stereo_separation)
        && (t.polarity, t.swap, t.enabled) == (fresh.polarity, fresh.swap, fresh.enabled)
}

/// Whether insert `n` is free (see the module's text).
pub fn is_free(s: &Session, n: u16) -> bool {
    free_but(s, n, None)
}

/// `is_free`, not counting channel `row` (the one being linked, which the rack has already routed somewhere).
fn free_but(s: &Session, n: u16, row: Option<usize>) -> bool {
    n >= 1
        && track(s, n).is_some_and(untouched)
        && !s.project.channels.iter().enumerate().any(|(i, c)| c.mixer_track == n && Some(i) != row)
        && !s.project.mixer.iter().any(|m| m.index != n && (m.routes.contains(&n) || m.send_levels.iter().any(|(d, _)| *d == n)))
        && crate::track_links::audio_tracks_of(s, n).is_empty()
}

/// The first free insert.
pub fn free_insert(s: &Session) -> Option<u16> {
    (1..=inserts(s)).find(|&n| is_free(s, n))
}

fn insert_except(s: &mut Session, row: Option<usize>) -> u16 {
    match (1..=inserts(s)).find(|&n| free_but(s, n, row)) {
        Some(n) => n,
        None => add_track_in(s, None),
    }
}

/// A free insert, or a new one added at the end.
pub fn insert_for_new(s: &mut Session) -> u16 {
    insert_except(s, None)
}

/// Channel `row` plays through a mixer track of its own, named and coloured like it.
pub fn link_channel(s: &mut Session, row: usize) {
    let n = insert_except(s, Some(row));
    let Some(ch) = s.project.channels.get(row) else { return };
    let (name, color) = (ch.name.clone().filter(|n| !n.trim().is_empty()), ch.color);
    s.project.get_mut().channels[row].mixer_track = n;
    if let Some(m) = track_mut(s, n) {
        m.name = name;
        m.color = color;
    }
}

/// The name a playlist track goes by in a name: `None` while it still has its default (no name, or "Track n").
fn own_name(s: &Session, t: u16) -> Option<String> {
    let name = crate::edit::playlist::track_info(s, t)?.name.clone()?;
    let name = name.trim();
    let default = format!("Track {}", t + 1);
    (!name.is_empty() && name != default).then(|| name.to_string())
}

/// A mixer track for the audio track `t` (a free one or a new one), named after the track or else after `file_name`,
/// coloured like the track, and the track linked to it: the mixer track.
pub fn link_audio_track(s: &mut Session, t: u16, file_name: &str) -> u16 {
    let n = insert_for_new(s);
    let name = own_name(s, t).unwrap_or_else(|| file_name.to_string());
    let color = crate::edit::playlist::track_info(s, t).and_then(|i| i.color);
    if let Some(m) = track_mut(s, n) {
        m.name = Some(name).filter(|n| !n.is_empty());
        m.color = color;
    }
    crate::track_links::set_link(s, t, TrackLink::audio(n));
    n
}

/// Playlist track `t` was renamed from `old` (its stored name): the mixer track it plays through follows, when that
/// carries `old` (or the file name it was given) or no name.
pub fn track_renamed(s: &mut Session, t: u16, old: Option<&str>) {
    let Some(n) = crate::track_links::audio_mixer(s, t).filter(|&n| n > 0) else { return };
    let new = own_name(s, t);
    // The name the mixer track was given from a file dropped on the track still counts as the track's own.
    let stems: Vec<String> = s
        .project
        .channels
        .iter()
        .filter(|c| c.mixer_track == n)
        .filter_map(|c| c.sample_path.as_deref())
        .filter_map(|p| std::path::Path::new(p).file_stem().map(|f| f.to_string_lossy().into_owned()))
        .collect();
    let Some(m) = track_mut(s, n) else { return };
    let follows = match &m.name {
        None => true,
        Some(a) => old.is_some_and(|o| a == o) || stems.contains(a),
    };
    if follows && let Some(new) = new {
        m.name = Some(new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{By, Command, apply_in};

    fn session() -> Session {
        let st = crate::settings_file::SettingsStore::memory();
        Session::new(crate::projects::default_project(&st), crate::transport::Transport::new(None), st)
    }

    fn cmd(j: serde_json::Value) -> Command {
        serde_json::from_value(j).unwrap()
    }

    fn add(s: &mut Session, name: &str, color: Option<&str>) -> usize {
        let _ = color;
        apply_in(s, &By::User, None, vec![cmd(serde_json::json!({"op": "add_channel", "name": name}))]).unwrap();
        s.project.channels.len() - 1
    }

    fn wav(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("eros-autolink-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let data: Vec<u8> = (0..4800u32).flat_map(|i| (((i % 100) as i16 - 50) * 100).to_le_bytes()).collect();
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
        std::fs::write(&path, b).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_new_rack_channel_gets_a_mixer_track_of_its_own_named_like_it() {
        let mut s = session();
        let a = add(&mut s, "Kick", None);
        let b = add(&mut s, "Snare", None);
        let (ma, mb) = (s.project.channels[a].mixer_track, s.project.channels[b].mixer_track);
        assert!(ma >= 1 && mb >= 1 && ma != mb, "two channels, two tracks: {ma} {mb}");
        assert_eq!(track(&s, ma).unwrap().name.as_deref(), Some("Kick"));
        assert_eq!(track(&s, mb).unwrap().name.as_deref(), Some("Snare"));
        assert_eq!(track(&s, ma).unwrap().color, s.project.channels[a].color);
        assert!(!is_free(&s, ma) && !is_free(&s, mb));
    }

    #[test]
    fn a_new_insert_is_made_when_none_is_free() {
        let mut s = session();
        for n in 1..=inserts(&s) {
            track_mut(&mut s, n).unwrap().name = Some(format!("used {n}"));
        }
        let before = inserts(&s);
        assert!(free_insert(&s).is_none());
        let row = add(&mut s, "Lead", None);
        assert_eq!(inserts(&s), before + 1);
        assert_eq!(s.project.channels[row].mixer_track, before + 1);
        assert_eq!(track(&s, before + 1).unwrap().name.as_deref(), Some("Lead"));
    }

    #[test]
    fn audio_dropped_on_an_unlinked_track_gets_a_mixer_track_the_next_clips_share() {
        let mut s = session();
        crate::edit::playlist::arr_mut(&mut s).tracks[2].name = Some("Vocals".into());
        let (a, b) = (wav("one.wav"), wav("two.wav"));
        crate::edit::playlist::add_audio_clip_on(&mut s, &a, 2, 0, None, None).unwrap();
        let m = crate::track_links::audio_mixer(&s, 2).expect("the track is linked");
        assert!(m >= 1);
        assert_eq!(track(&s, m).unwrap().name.as_deref(), Some("Vocals"), "named after the track");
        crate::edit::playlist::add_audio_clip_on(&mut s, &b, 2, 960, None, None).unwrap();
        assert_eq!(crate::track_links::audio_mixer(&s, 2), Some(m), "same mixer track");
        let ch: Vec<u16> = s.project.channels.iter().filter(|c| c.sample_path.is_some()).map(|c| c.mixer_track).collect();
        assert_eq!(ch, vec![m, m]);
    }

    #[test]
    fn a_track_with_the_default_name_gives_the_file_name_and_a_rename_follows() {
        let mut s = session();
        crate::edit::playlist::arr_mut(&mut s).tracks[0].name = None;
        let a = wav("drums.wav");
        crate::edit::playlist::add_audio_clip_on(&mut s, &a, 0, 0, None, None).unwrap();
        let m = crate::track_links::audio_mixer(&s, 0).unwrap();
        assert_eq!(track(&s, m).unwrap().name.as_deref(), Some("drums"));
        apply_in(&mut s, &By::User, None, vec![cmd(serde_json::json!({"op": "set_playlist_track", "track": 1, "name": "Beat"}))])
            .unwrap();
        assert_eq!(track(&s, m).unwrap().name.as_deref(), Some("Beat"));
        // A name the owner gave the mixer track stays.
        track_mut(&mut s, m).unwrap().name = Some("Mine".into());
        apply_in(&mut s, &By::User, None, vec![cmd(serde_json::json!({"op": "set_playlist_track", "track": 1, "name": "Loop"}))])
            .unwrap();
        assert_eq!(track(&s, m).unwrap().name.as_deref(), Some("Mine"));
    }

    #[test]
    fn undo_and_redo_take_the_mixer_track_along() {
        let mut s = session();
        let free = free_insert(&s);
        let before = (s.project.mixer.len(), track(&s, 1).unwrap().name.clone());
        let row = add(&mut s, "Pad", None);
        let m = s.project.channels[row].mixer_track;
        assert_eq!(track(&s, m).unwrap().name.as_deref(), Some("Pad"));
        crate::history::undo_in(&mut s).unwrap();
        assert_eq!((s.project.mixer.len(), track(&s, 1).unwrap().name.clone()), before);
        assert_eq!(free_insert(&s), free, "the insert is free again");
        crate::history::redo_in(&mut s).unwrap();
        let row = s.project.channels.len() - 1;
        assert_eq!(track(&s, s.project.channels[row].mixer_track).unwrap().name.as_deref(), Some("Pad"));
        // A rename of an audio track, undone, gives the mixer track its name back.
        crate::edit::playlist::arr_mut(&mut s).tracks[1].name = Some("Bass".into());
        let w = wav("bass.wav");
        crate::edit::playlist::add_audio_clip_on(&mut s, &w, 1, 0, None, None).unwrap();
        let m = crate::track_links::audio_mixer(&s, 1).unwrap();
        apply_in(&mut s, &By::User, None, vec![cmd(serde_json::json!({"op": "set_playlist_track", "track": 2, "name": "Sub"}))])
            .unwrap();
        assert_eq!(track(&s, m).unwrap().name.as_deref(), Some("Sub"));
        crate::history::undo_in(&mut s).unwrap();
        assert_eq!(track(&s, m).unwrap().name.as_deref(), Some("Bass"));
    }

    #[test]
    fn the_mixer_has_no_limit_of_tracks() {
        let mut s = session();
        let rows: Vec<usize> = (0..40).map(|i| add(&mut s, &format!("Ch {i}"), None)).collect();
        let tracks: std::collections::BTreeSet<u16> = rows.iter().map(|&r| s.project.channels[r].mixer_track).collect();
        assert_eq!(tracks.len(), 40, "40 channels, 40 mixer tracks");
        assert!(inserts(&s) >= 40);
    }
}
