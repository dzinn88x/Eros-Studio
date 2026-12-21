// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Eros Studio: https://github.com/dzinn88x/Eros-Studio (a fork of Lemon Studio)

//! Playlist track groups mirrored in the mixer (Eros Studio's design, EROS_GROUP).
//!
//! A group track of the playlist (a track with grouped tracks under it) that is linked to a mixer track is that group's
//! bus; the mixer tracks its grouped audio tracks are linked to are the group's members. Routing the group sends every
//! member to the bus alone, and the bus to the master unless it already goes somewhere (a loop is never made: the
//! mixer's own check). In the mixer the members sit under the group's strip with a bar over them and hide while the
//! playlist group is collapsed, so the playlist's collapse button and the mixer's are one switch.

use crate::app::State;
use os_session::control::command::Command;

/// One playlist group seen from the mixer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// The group track of the playlist (0-based).
    pub track: u16,
    /// Its mixer track: the bus.
    pub bus: u16,
    /// The mixer tracks the group's audio tracks are linked to, in track order (not the bus, not the master).
    pub members: Vec<u16>,
    pub collapsed: bool,
}

/// The groups of the current arrangement that have a bus.
pub fn groups(s: &State) -> Vec<Group> {
    use crate::playlist::{is_group_track, track_info, TRACKS};
    let mut v: Vec<Group> = Vec::new();
    for t in 0..TRACKS {
        let Some(info) = track_info(&s.session, t) else { continue };
        if is_group_track(&s.session, t) {
            let bus = info.link.audio_mixer().filter(|&m| m != 0);
            if let Some(bus) = bus {
                v.push(Group { track: t, bus, members: Vec::new(), collapsed: info.collapsed });
            }
        } else if let (Some(lead), Some(m)) = (crate::playlist::group_track(&s.session, t), info.link.audio_mixer()) {
            if let Some(g) = v.iter_mut().find(|g| g.track == lead) {
                if m != 0 && m != g.bus && !g.members.contains(&m) {
                    g.members.push(m);
                }
            }
        }
    }
    v
}

/// The mixer tracks the strips of which are hidden: the members of the collapsed groups.
pub fn hidden(s: &State) -> Vec<u16> {
    groups(s).into_iter().filter(|g| g.collapsed).flat_map(|g| g.members).collect()
}

/// The group `mixer` is the bus or a member of (for the bar over its strip), and whether it is the bus.
pub fn of_strip(s: &State, mixer: u16) -> Option<(Group, bool)> {
    groups(s).into_iter().find_map(|g| {
        let bus = g.bus == mixer;
        (bus || g.members.contains(&mixer)).then_some((g, bus))
    })
}

/// The collapse button of the group whose bus is strip `mixer`: the playlist's switch.
pub fn toggle(s: &mut State, mixer: u16) -> bool {
    let Some(g) = groups(s).into_iter().find(|g| g.bus == mixer) else { return false };
    crate::playlist::snapshot(&mut s.session);
    crate::playlist::toggle_collapse(&mut s.session, g.track);
    true
}

/// Routes the group led by playlist track `track` through its bus, as one undo step: its members go to the bus alone and
/// the bus goes to the master when it goes nowhere. The message says what could not be done.
pub fn route(s: &mut State, track: u16) -> Option<String> {
    let Some(g) = groups(s).into_iter().find(|g| g.track == track) else {
        return Some("Route group: the group track is not linked to a mixer track (Track mode ▸ Audio track)".into());
    };
    if g.members.is_empty() {
        return Some("Route group: no track of the group is linked to a mixer track".into());
    }
    crate::mixer::track_ids(s);
    let (mut c, mut skipped) = (Vec::new(), Vec::new());
    for &m in &g.members {
        if crate::edit::mixer::makes_loop(&s.session, m, g.bus) {
            skipped.push(crate::edit::mixer::name(&s.session, m));
            continue;
        }
        c.extend(crate::mixer::unroute_all(s, m, Some(g.bus)));
        let (Some(from), Some(to)) = (crate::mixer::id_of(s, m), crate::mixer::id_of(s, g.bus)) else { continue };
        if crate::edit::mixer::send(&s.session, m, g.bus).is_none() {
            c.push(Command::SetSend { from, to, level: Some(0.8) });
        }
    }
    let no_exit = crate::mixer::track(&s.session, g.bus).is_some_and(|b| b.routes.is_empty());
    if no_exit {
        if let (Some(from), Some(to)) = (crate::mixer::id_of(s, g.bus), crate::mixer::id_of(s, 0)) {
            c.push(Command::SetSend { from, to, level: Some(0.8) });
        }
    }
    let e = crate::control_ui::command(s, "Route group to its bus", None, c).err();
    e.or_else(|| (!skipped.is_empty()).then(|| format!("Route group: {} would make a loop, left as it was", skipped.join(", "))))
}
